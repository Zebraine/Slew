//! Exact geometry is one journal operation even when an elbow emits two wires.
use super::*;
use slew_core::{
    Connectivity,
    routing::{self, RouteCorner},
};

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Contact {
    Terminal {
        endpoint: connect::Endpoint,
        at: Value,
    },
    Wire {
        wire: Reference,
        at: Value,
    },
}

#[allow(clippy::too_many_arguments)]
fn authorize(
    contacts: &[Contact],
    segments: &[(Point, Point)],
    axes: &mut axes::Axes<'_>,
    project: &Project,
    owner: Id,
    aliases: &Aliases,
    nets: &Connectivity<'_>,
) -> Result<BTreeSet<(Point, usize)>> {
    let c = &project.circuit(owner).unwrap().circuit;
    let mut allowed = BTreeSet::new();
    if contacts.len() > routing::MAX_SEGMENTS {
        return Err(field_error("contacts", "Too many contacts."));
    }
    for (i, contact) in contacts.iter().enumerate() {
        let field = format!("contacts[{i}]");
        let value = match contact {
            Contact::Terminal { at, .. } | Contact::Wire { at, .. } => at,
        };
        let at = axes.point(value, None, &format!("{field}.at"))?;
        let invalid = || {
            field_error(
                &format!("{field}.at"),
                "Expected a contact on both the selected item and the new path.",
            )
        };
        if !segments
            .iter()
            .any(|&(a, b)| slew_core::Wire { id: 0, a, b }.contains(at))
        {
            return Err(invalid());
        }
        let selector = |mut e: Error, key: &str| {
            e.details["field_path"] = format!("{field}.{key}").into();
            e
        };
        let net = match contact {
            Contact::Terminal { endpoint, .. } => {
                let port = endpoint
                    .resolve(project, owner, aliases)
                    .map_err(|e| selector(e, "endpoint"))?;
                aliases.resolved(
                    owner,
                    port.0,
                    Role::Constraint,
                    &format!("{field}.endpoint"),
                );
                nets.terminals
                    .iter()
                    .find(|t| (t.component.id, t.index) == port && t.point == at)
                    .ok_or_else(invalid)?
                    .net
            }
            Contact::Wire { wire, .. } => {
                let (_, id) = wire
                    .resolve_in(project, AgentIdKind::Wire, Some(owner), aliases)
                    .map_err(|e| selector(e, "wire"))?;
                aliases.resolved(owner, id, Role::Constraint, &format!("{field}.wire"));
                nets.wire_nets[c
                    .wires
                    .iter()
                    .position(|w| w.id == id && w.contains(at))
                    .ok_or_else(invalid)?]
            }
        };
        allowed.insert((at, net));
    }
    Ok(allowed)
}

pub(super) fn apply(
    op: &ProjectOp,
    project: &mut Project,
    owner: Id,
    aliases: &Aliases,
    ids: &mut BatchIds,
    result: &mut Change,
) -> Result<()> {
    use ProjectOp::*;
    let raw = matches!(op, AddRawWire { .. } | AddRawPolyline { .. });
    let single = matches!(op, AddWire { .. } | AddRawWire { .. });
    let contacts = match op {
        AddWire { contacts, .. } | AddPolyline { contacts, .. } => contacts.as_slice(),
        _ => &[],
    };
    let mut axes = axes::Axes::new(project, owner, aliases);
    let (points, corner) = match op {
        AddWire { from, to, .. } | AddRawWire { from, to, .. } => (
            vec![axes.point(from, None, "from")?, axes.point(to, None, "to")?],
            RouteCorner::Auto,
        ),
        AddPolyline { points, corner, .. } | AddRawPolyline { points, corner, .. } => {
            if points.len() > routing::MAX_SEGMENTS + 1 {
                return Err(field_error("points", "At most 257 input points."));
            }
            (
                points
                    .iter()
                    .enumerate()
                    .map(|(i, p)| axes.point(p, None, &format!("points[{i}]")))
                    .collect::<Result<Vec<_>>>()?,
                *corner,
            )
        }
        _ => unreachable!(),
    };
    let segments = routing::polyline(&points, corner, raw).map_err(|failure| {
        let field = if single {
            "to".to_owned()
        } else if failure.reason == "point_count" {
            "points".to_owned()
        } else if failure.reason == "missing_corner" {
            "corner".to_owned()
        } else {
            format!("points[{}]", failure.index)
        };
        let mut e = field_error(
            &field,
            "Use distinct grid points and an explicit elbow for each diagonal pair.",
        );
        e.details["reason"] = failure.reason.into();
        e.details["point_index"] = failure.index.into();
        e
    })?;
    if !raw {
        let c = &project.circuit(owner).unwrap().circuit;
        let nets = c.connectivity();
        let allowed = authorize(
            contacts, &segments, &mut axes, project, owner, aliases, &nets,
        )?;
        let stops = ids.stops.entry(owner).or_default();
        for &(p, _) in &allowed {
            stops.insert(p);
            ids.journal.stop(owner, p);
        }
        routing::check_polyline(c, &nets, &segments, &allowed, stops).map_err(|(i, b)| {
            let mut e = connect::route_error(
                routing::RouteError::BlockedAt {
                    blocker: b,
                    waypoint: None,
                },
                owner,
                &[],
                None,
            );
            let (a, b) = segments[i];
            e.details["segment_index"] = i.into();
            e.details["field_path"] = if single {
                if e.details["conflict_point"] == json!(super::super::point(a)) {
                    "from".into()
                } else {
                    "to".into()
                }
            } else {
                "points".into()
            };
            e.details["leg"] = json!({"from":super::super::point(a),"to":super::super::point(b)});
            e
        })?;
        // Normalize a disposable copy with this exact set of stops. No cut,
        // allocation or fixed-layout boundary on the real candidate is consumed.
        let mut preview = c.clone();
        let inserted = segments
            .iter()
            .map(|&(a, b)| preview.add_wire(a, b).unwrap())
            .collect::<Vec<_>>();
        let report = preview
            .normalize_with_evidence(stops, journal::LIMIT)
            .map_err(|e| journal::admission(e, "normalization"))?;
        let surviving = inserted
            .iter()
            .flat_map(|id| &report.mapped[id])
            .copied()
            .collect::<BTreeSet<_>>();
        let nodes = preview
            .wires
            .iter()
            .filter(|w| surviving.contains(&w.id))
            .flat_map(|w| [w.a, w.b])
            .collect::<BTreeSet<_>>();
        for (w, &net) in c.wires.iter().zip(&nets.wire_nets) {
            if report.mapped[&w.id].iter().any(|id| surviving.contains(id))
                || nodes
                    .iter()
                    .any(|&p| w.contains(p) && !allowed.contains(&(p, net)))
            {
                return Err(field_error(
                    "contacts",
                    "Normalization would create an unauthorized wire join.",
                ));
            }
        }
        if !allowed.iter().all(|(p, _)| nodes.contains(p)) {
            return Err(field_error(
                "contacts",
                "A requested join did not survive normalization.",
            ));
        }
    }
    let change = &mut result.value;
    change["circuit"] = owner.into();
    axes.record(change);
    let c = circuit(project, owner)?;
    let mut inserted = Vec::new();
    let mut items = Vec::new();
    for (a, b) in segments {
        let id = c.add_wire(a, b).expect("validated segment");
        // Keep the frozen add_wire creation key for intentional raw edits.
        let mut item = if single {
            change.clone()
        } else {
            json!({"circuit":owner})
        };
        item["op"] = "add_wire".into();
        item["from"] = json!(super::super::point(a));
        item["to"] = json!(super::super::point(b));
        if single {
            ids.add_item(owner, c, AgentIdKind::Wire, id, &mut item, "id");
            for key in ["from", "to", "id", "agent_id"] {
                change[key] = item[key].take();
            }
        } else {
            item["id"] = id.into();
            let tag = *c
                .agent_ids
                .items
                .entry(id)
                .or_insert_with(|| ids.creation(&item));
            item["agent_id"] = AgentIdKind::Wire.encode(tag).into();
            let wire = *c.wires.iter().rev().find(|w| w.id == id).unwrap();
            ids.journal
                .wire(owner, wire, tag, &format!("segments[{}].id", items.len()));
            item.as_object_mut().unwrap().remove("op");
            items.push(item);
        }
        inserted.push(id);
    }
    if !single {
        change["segments"] = items.into();
    }
    change["collision_checks"] = (!raw).into();
    change["wire_ids"] = json!([]);
    change["wire_agent_ids"] = json!([]);
    result.routed.insert(owner, inserted);
    Ok(())
}
