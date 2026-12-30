//! Stage all structure before either routing bank sees a request.
mod auto;
mod cut;
mod plan;
mod replay;
pub use auto::AutoPartition;
use auto::Group;
use plan::{Config, Selection, at_group};
pub(super) use replay::{Approval, Binding};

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
    #[serde(flatten)]
    group: Group,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) approval: Option<Approval>,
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

impl Link {
    fn validate(&self, owner: Id, side: &str) -> Result<()> {
        let Some(guide) = &self.guide else {
            return Ok(());
        };
        let check = if self.ports.len() > 63 {
            Err(super::field_error(
                &self.field,
                "A guided boundary accepts at most 63 contacts per side.",
            ))
        } else {
            guide
                .check(self.ports.len() + 1)
                .map_err(|err| connect::route_error(err, owner, &self.ports, Some(guide)))
        };
        check.map_err(|mut e| {
            guide_path(&mut e, &self.field);
            e.details["boundary_index"] = self.boundary.into();
            e.details["side"] = side.into();
            e
        })
    }
}

type Package = serde_json::Map<String, Value>;

struct Prepared {
    child: Id,
    expected: Partition,
    inside: Bank,
    outside: Bank,
    links: Vec<(usize, Port, Link, String)>,
    resolved: Value,
    step: Change,
}

impl Spec {
    pub(super) fn apply(
        &self,
        project: &mut Project,
        aliases: &mut Aliases,
        ids: &mut BatchIds,
        result: &mut Change,
        previous: &mut [Change],
        remaining: &mut usize,
    ) -> Result<()> {
        let owner = self.scope.required(project, aliases)?;
        self.policy.validate("policy")?;
        let c = circuit(project, owner)?;
        super::remap(owner, previous, &ids.normalize_wires(owner, c)?)?;
        let topology = project.circuit(owner).unwrap().circuit.connectivity();
        let groups = std::slice::from_ref(&self.group);
        let plan = Selection::new(
            project,
            owner,
            aliases,
            &topology,
            groups,
            false,
            remaining,
            BTreeMap::new(),
        )?;
        Config {
            owner,
            grouped: false,
            limits: None,
            policy: &self.policy,
            routing: self.routing,
        }
        .execute(project, groups, plan, aliases, ids, result, previous)
    }
}

fn add(
    project: &mut Project,
    owner: Id,
    component: Component,
    ids: &mut BatchIds,
    item: &mut Value,
    path: &str,
) -> Result<Id> {
    super::edit::validate_component(&component, project)?;
    let c = circuit(project, owner)?;
    let id = c.add_component(component);
    ids.add_item(owner, c, AgentIdKind::Component, id, item, path);
    Ok(id)
}

impl Group {
    fn selection(&self, project: &Project, owner: Id, aliases: &Aliases) -> Result<BTreeSet<Id>> {
        if self.components.is_empty() {
            return Err(invalid("Select at least one component to extract."));
        }
        let mut selected = BTreeSet::new();
        for (index, reference) in self.components.iter().enumerate() {
            let path = format!("components[{index}]");
            let (_, id) = reference
                .resolve_in(project, AgentIdKind::Component, Some(owner), aliases)
                .map_err(|mut e| {
                    e.details["field_path"] = path.clone().into();
                    e.details["selector"] = json!(reference);
                    e
                })?;
            aliases.resolved(owner, id, super::Role::Read, &path);
            if !selected.insert(id) {
                return Err(super::field_error(
                    &path,
                    "Duplicate component in extraction.",
                ));
            }
            let part = project
                .circuit(owner)
                .unwrap()
                .circuit
                .component(id)
                .unwrap();
            if part.kind == Kind::Pin {
                return Err(super::field_error(
                    &path,
                    "Pins define the source interface and cannot be extracted.",
                ));
            }
        }
        Ok(selected)
    }

    fn prepare(
        &self,
        project: &mut Project,
        owner: Id,
        aliases: &mut Aliases,
        ids: &mut BatchIds,
        cut: cut::Cut,
        routing: BankOptions,
    ) -> Result<Prepared> {
        let selected = cut.selected;
        let moving = cut.moving;
        let choices = cut.choices;
        let mut step = Change::default();
        let change = &mut step.value;
        let mut resolved = json!(self);
        let position = self.position.map(point).transpose()?;
        if position.is_some_and(|p| p.x % 10 != 0 || p.y % 10 != 0) {
            let mut error =
                super::field_error("position", "Place the new instance on the 10-unit grid.");
            error.details["phase"] = "placement".into();
            error.details["reason"] = "off_grid".into();
            return Err(error);
        }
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

        change["candidate_ids"] = json!(selected);
        change["name"] = self.name.clone().into();
        change["circuit_id"] = child.into();
        change["component_count"] = selected.len().into();
        let mut impacts = vec![];
        let mut min = Point::new(i32::MAX, i32::MAX);
        let mut max = Point::new(i32::MIN, i32::MIN);
        for part in &moving {
            let (a, b) = part.grid_bounds();
            min = Point::new(min.x.min(a.x), min.y.min(a.y));
            max = Point::new(max.x.max(b.x), max.y.max(b.y));
        }
        let center = Point::new((min.x + max.x) / 2, (min.y + max.y) / 2);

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
            if let Some(impact) = auto::impact(part.kind) {
                let plugin = part
                    .plugin
                    .as_ref()
                    .map(|p| json!({"plugin":p.plugin,"version":p.version,"tool":p.tool.id}));
                impacts.push(json!({"source_id":old,"kind":part.kind.name(),"plugin":plugin,"ui_impact":impact}));
            }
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
        let child_wires = step.routed.entry(child).or_default();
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
        let mut inferred_fields = vec![];
        let mut resolved_choices = vec![Value::Null; cut.boundaries.len()];
        let mut implicit_index = choices.len();
        for boundary in cut.boundaries {
            let choice = choices.get(&boundary.net);
            let boundary_index = choice.map_or_else(
                || {
                    let i = implicit_index;
                    implicit_index += 1;
                    i
                },
                |c| c.0,
            );
            let path = format!("boundaries[{boundary_index}]");
            let choice = choice.map(|c| &c.1);
            let inside_guide = choice
                .and_then(|c| c.inside_guide.clone())
                .filter(|g| g != &Guide::default());
            let outside_guide = choice
                .and_then(|c| c.outside_guide.clone())
                .filter(|g| g != &Guide::default());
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

            let inside_ports: Vec<_> = boundary
                .inside
                .iter()
                .map(|&(id, p)| (mapping[&id], p))
                .collect();
            let witness = choice
                .map(|c| c.endpoint.clone())
                .unwrap_or_else(|| connect::Endpoint::local(boundary.inside[0]));
            resolved_choices[boundary_index] = json!(Choice {
                endpoint: witness.clone(),
                bits: Some(boundary.bits),
                output: Some(boundary.output),
                label: Some(item["label"].as_str().unwrap().into()),
                pin_at: Some([x, y]),
                symbol_at: None,
                inside_guide: inside_guide.clone(),
                outside_guide: outside_guide.clone(),
            });
            let mut inferred = vec![];
            if choice.is_none() {
                inferred.push("endpoint");
            }
            if choice.is_none_or(|c| c.bits.is_none()) {
                inferred.push("bits");
            }
            if choice.is_none_or(|c| c.output.is_none()) {
                inferred.push("output");
            }
            if choice.is_none_or(|c| c.label.is_none()) {
                inferred.push("label");
            }
            if choice.is_none_or(|c| c.pin_at.is_none()) {
                inferred.push("pin_at");
            }
            inferred_fields.push(inferred);
            proposals.push(json!({"net":boundary.net,"boundary_index":boundary_index,"endpoint":witness,"inside":endpoints(&boundary.inside),"outside":endpoints(&boundary.outside),
                "inside_endpoints":rooted_endpoints((id,0),&inside_ports),
                "drivers":boundary.drivers,"bits":boundary.bits,"output":boundary.output,"pin":id,"label":item["label"],
                "pin_at":[x,y],"inside_guide":inside_guide,"outside_guide":outside_guide}));
            pins.push(item);
            expected.insert((id, 0), boundary.net);
            links.push((
                boundary.net,
                Link {
                    pin: id,
                    ports: vec![],
                    guide: outside_guide,
                    boundary: boundary_index,
                    field: format!("{path}.outside_guide"),
                },
            ));
            inside.push(Link {
                pin: id,
                ports: inside_ports,
                guide: inside_guide,
                boundary: boundary_index,
                field: format!("{path}.inside_guide"),
            });
        }
        change["boundary_pins"] = pins.into();
        change["boundaries"] = proposals.into();
        change["port_count"] = inside.len().into();
        change["budget"] = json!({"selected_components":selected.len(),"generated_pins":inside.len(),"components":selected.len()+inside.len(),"external_ports":inside.len(),"internal_wires":child_wires.len(),"routed_wires":null,"routed_tunnels":null});
        let mut fields = self.appearance.clone();
        if fields.get("kind") == Some(&json!("default")) {
            if fields.len() != 1 || !slots.is_empty() {
                return Err(super::field_error(
                    "appearance",
                    "Default interfaces do not accept package fields or symbol slots.",
                ));
            }
            for inferred in &mut inferred_fields {
                inferred.push("symbol_at");
            }
        } else {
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

            let generated: BTreeSet<_> = package["generated_pins"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pin| pin.as_u64().unwrap())
                .collect();
            for (link, inferred) in inside.iter().zip(&mut inferred_fields) {
                if generated.contains(&link.pin) {
                    inferred.push("symbol_at");
                }
            }
            for key in ["recipe", "generated_pins", "require_all_pins"] {
                change[key] = package[key].take();
            }
            resolved["appearance"] = change["recipe"].clone();
            resolved["appearance"]["ports"] = json!([]);
        }
        change["inferred_fields"] = json!(inferred_fields);
        check_limits(project)?;
        project.refresh_interfaces(false);
        let mut instance = project
            .instance(child, Point::ZERO)
            .expect("new definition");
        instance.position = placement(circuit(project, owner)?, &instance, center, position)
            .map_err(|mut e| {
                e.details["circuit"] = owner.into();
                e
            })?;
        let value = change;
        resolved["position"] = json!(coords(instance.position));
        value["bounds"] = json!([
            coords(instance.grid_bounds().0),
            coords(instance.grid_bounds().1)
        ]);
        value["ports"] = json!(instance.ports().into_iter().map(coords).collect::<Vec<_>>());
        value["position"] = json!(coords(instance.position));
        let mut item =
            json!({"circuit":owner,"circuit_id":child,"position":coords(instance.position)});
        let ports: BTreeMap<_, _> = instance
            .interface
            .ports
            .iter()
            .enumerate()
            .map(|(i, p)| (p.pin, i))
            .collect();
        let id = add(
            project,
            owner,
            instance,
            ids,
            &mut item,
            &format!("{}instance_id", aliases.prefix),
        )?;
        aliases.bind(
            self.instance_alias.as_deref(),
            AgentIdKind::Component,
            owner,
            id,
        )?;
        value["instance_id"] = id.into();
        value["instance_agent_id"] = item["agent_id"].take();

        for impact in &mut impacts {
            let old = impact["source_id"].as_u64().unwrap();
            impact["instance_path"] = json!([id, mapping[&old]]);
        }
        value["impacts"] = impacts.into();
        let def = project.circuit(child).unwrap();
        crate::project::appearance::report(def, &def.interface(), value)?;
        let slots = value["slots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| (s["pin"].as_u64().unwrap(), s["drawing"].clone()))
            .collect::<BTreeMap<_, _>>();
        let mut inner = Bank {
            options: routing,
            ..Default::default()
        };
        for link in inside {
            link.validate(child, "inside")?;
            inner.push((link.pin, 0), link, None);
        }
        let mut outer = vec![];
        let recipe = value["recipe"].clone();
        for (i, (b, (net, link))) in value["boundaries"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip(links)
            .enumerate()
        {
            b["symbol_at"] = slots[&link.pin].clone();
            // Freeze generated package slots by cut witness. At a corner the
            // point alone cannot preserve the label edge. Use the unique Pin
            // label bound by that witness and the recipe's side and offset.
            // A native default has no editable package slots.
            if !recipe.is_null() {
                let at = &b["symbol_at"];
                if (at[0] == 0 || at[0] == recipe["width"])
                    && (at[1] == 0 || at[1] == recipe["height"])
                {
                    let mut binding = recipe["ports"][i].clone();
                    binding["pin"] = json!({"label":b["label"]});
                    resolved["appearance"]["ports"]
                        .as_array_mut()
                        .unwrap()
                        .push(binding);
                } else {
                    resolved_choices[link.boundary]["symbol_at"] = at.clone();
                }
            }
            let port = (id, ports[&link.pin]);
            b["instance_endpoint"] = json!({"id":id,"port":port.1});
            outer.push((net, port, link, b["label"].as_str().unwrap().to_owned()));
        }
        resolved["boundaries"] = resolved_choices.into();
        Ok(Prepared {
            child,
            expected,
            inside: inner,
            outside: Bank {
                options: routing,
                ..Default::default()
            },
            links: outer,
            resolved,
            step,
        })
    }
}

fn rooted_endpoints(root: Port, ports: &[Port]) -> Vec<Value> {
    std::iter::once(root)
        .chain(ports.iter().copied().filter(|&p| p != root))
        .map(|p| json!(connect::Endpoint::local(p)))
        .collect()
}

fn endpoints(ports: &[Port]) -> Vec<Value> {
    ports
        .iter()
        .map(|&p| json!(connect::Endpoint::local(p)))
        .collect()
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
        let (mut outcomes, summary) = connect::batch(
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
        for ((outcome, (boundary, _)), request) in outcomes
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip(self.fields)
            .zip(self.requests)
        {
            outcome["boundary_index"] = boundary.into();
            outcome["side"] = side.into();
            outcome["endpoints"] = json!(endpoints(&request.endpoints));
            if let Some(group) = change.value.get("group_index") {
                outcome["group_index"] = group.clone();
            }
        }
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
        if matches!(part.kind, Kind::Frame | Kind::Callout) {
            continue;
        }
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
