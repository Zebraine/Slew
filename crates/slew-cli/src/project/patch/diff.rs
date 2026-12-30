//! Derive every requested projection from the normalized candidate before publication.
use super::*;
use crate::project::{geometry, point, wire_summary};
use slew_core::CircuitDefinition;

fn placed(def: &CircuitDefinition, c: &Component) -> Value {
    let mut value = json!({"circuit":def.id,"id":c.id,"agent_id":AgentIdKind::Component.encode(def.circuit.agent_ids.items[&c.id]),"kind":c.kind.name(),"position":point(c.position),"facing":c.facing});
    geometry::placed(c, &mut value);
    value
}

pub(super) fn contacts(def: &CircuitDefinition, c: &Component) -> Value {
    let ports = c.ports();
    c.interface.ports.iter().zip(ports).map(|(pin,p)|{
        let wires:Vec<_>=def.circuit.wires.iter().filter(|w|w.contains(p)).map(|w|w.id).collect();
        let peers:Vec<_>=def.circuit.components.iter().filter(|other|other.id!=c.id)
            .flat_map(|other|other.ports().into_iter().enumerate().filter_map(move |(i,pos)|(pos==p).then_some((other.id,i)))).collect();
        json!({"pin":pin.pin,"position":point(p),"bits":pin.bits,"output":pin.output,"wires":wires,"peers":peers})
    }).collect()
}

fn sheet(
    id: Id,
    old: Option<&CircuitDefinition>,
    new: Option<&CircuitDefinition>,
    ids: &BatchIds,
) -> Value {
    fn index(def: Option<&CircuitDefinition>) -> BTreeMap<Id, &Component> {
        def.into_iter()
            .flat_map(|d| d.circuit.components.iter().map(|c| (c.id, c)))
            .collect()
    }
    let before = index(old);
    let after = index(new);
    let mut components = vec![];
    let mut parent_contacts = vec![];
    let mut component_ids = BTreeMap::new();
    for &key in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
        let a = before.get(&key).copied();
        let b = after.get(&key).copied();
        if a == b {
            continue;
        }
        components.push(json!({"id":key,"before":a.map(|c|placed(old.unwrap(),c)),"after":b.map(|c|placed(new.unwrap(),c))}));
        if let (Some(a), Some(b)) = (a, b)
            && matches!(a.kind, Kind::Subcircuit(_))
            && (a.interface.ports != b.interface.ports || a.ports() != b.ports())
        {
            parent_contacts.push(json!({"component":key,"before":contacts(old.unwrap(),a),"after":contacts(new.unwrap(),b)}));
        }
        component_ids.insert(key, b.map(|c| (id, c.id)));
    }
    for (&(owner, source), &target) in &ids.moved {
        if owner == id {
            component_ids.insert(source, Some(target));
        }
    }
    let before = wire_index(old);
    let after = wire_index(new);
    let mut wires = vec![];
    let mut wire_ids = ids.wires.get(&id).cloned().unwrap_or_default();
    for &key in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
        let a = before.get(&key);
        let b = after.get(&key);
        if a != b {
            wires.push(json!({"id":key,"before":a,"after":b}));
            wire_ids
                .entry(key)
                .or_insert_with(|| b.map(|_| key).into_iter().collect());
        }
    }
    json!({"circuit":id,"before":old.map(|d|&d.name),"after":new.map(|d|&d.name),"components":components,"wires":wires,"component_ids":component_ids,"wire_ids":wire_ids,"parent_contacts":parent_contacts})
}

fn wire_index(def: Option<&CircuitDefinition>) -> BTreeMap<Id, Value> {
    def.into_iter()
        .flat_map(|d| {
            d.circuit
                .wires
                .iter()
                .map(|w| (w.id, wire_summary(w, &d.circuit.agent_ids)))
        })
        .collect()
}

pub(super) fn project(
    session: &Session,
    candidate: &Project,
    aliases: &Aliases,
    ids: &BatchIds,
    options: &Options,
    fonts: &FontCache,
) -> Result<Value> {
    let mut result = json!({});
    let wants = |field: &str| options.inspect.iter().any(|s| s == field);
    let diff = options.dry_run || wants("diff");
    let mut inspection = session.inspect_project(candidate);
    if wants("check") {
        result["check"] = inspection.check(None, None, crate::CheckScope::Definition)?;
    }
    if wants("metrics") {
        let request = options.metrics_options.clone().unwrap_or_default();
        // A preview page must continue on a repeated preview or the applied revision.
        if request.query.net_limit.is_some() || request.query.net_cursor.is_some() {
            let changed = candidate != session.project.as_ref();
            if changed || !ids.fresh.is_empty() {
                inspection.revision = session.next_revision()?;
            }
            inspection.dirty |= changed;
        }
        result["metrics"] = inspection.metrics(request.circuit.as_ref(), request.query, fonts)?;
    }
    if wants("netlist") {
        result["netlist"] = inspection.netlist(None, &Default::default())?;
    }
    if diff || wants("final") {
        result["aliases"] = json!(aliases.bindings());
        result["final"]=candidate.circuits.iter().map(|d|{
            let components:Vec<_>=d.circuit.components.iter().map(|c|placed(d,c)).collect();
            let wires:Vec<_>=d.circuit.wires.iter().map(|w|wire_summary(w,&d.circuit.agent_ids)).collect();
            json!({"circuit":d.id,"wires":wires,"agent_id":d.circuit.agent_ids.circuit.map(|tag|AgentIdKind::Circuit.encode(tag)),"components":components})
        }).collect();
        result["moved"] = ids
            .moved
            .iter()
            .map(|(&(owner, id), target)| {
                let agent = ids.journal.object(owner, id).map(|o| &o.agent_id);
                json!({"circuit":owner,"id":id,"agent_id":agent,"to":target})
            })
            .collect();
    }
    if diff {
        let sheets: BTreeSet<_> = session
            .project
            .circuits
            .iter()
            .chain(&candidate.circuits)
            .map(|d| d.id)
            .collect();
        let changes: Vec<_> = sheets
            .into_iter()
            .filter_map(|id| {
                let old = session.project.circuit(id);
                let new = candidate.circuit(id);
                (old != new).then(|| sheet(id, old, new, ids))
            })
            .collect();
        result["diff"] = json!({"circuits":changes,"main_before":session.project.main,"main_after":candidate.main});
        let fields = super::diff_fields::Fields::default().diff(&session.project, candidate);
        result["diff"]
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
    }
    Ok(result)
}
