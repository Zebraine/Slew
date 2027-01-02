use super::{Fixture, SOURCE};
use serde_json::{Value, json};
use slew_core::AgentIdKind;
use std::{collections::BTreeSet, fs};

fn tags(circuit: &Value, group: &str) -> BTreeSet<String> {
    circuit[group]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["agent_id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn session_ids_are_stable_through_previews_rollback_moves_updates_and_wire_splits() {
    let mut f = Fixture::new(&SOURCE);
    let initial = f.snapshot();
    assert_eq!(f.snapshot(), initial);
    assert_eq!(fs::read(&f.path).unwrap(), *SOURCE);
    let before = &initial["circuits"][0];
    assert!(
        AgentIdKind::Circuit
            .decode(before["agent_id"].as_str().unwrap())
            .is_some()
    );
    let pins = tags(before, "components");
    assert_eq!(pins.len(), 2);
    assert!(
        pins.iter()
            .all(|id| AgentIdKind::Component.decode(id).is_some())
    );
    let wire = before["wires"][0]["agent_id"].as_str().unwrap();
    assert!(AgentIdKind::Wire.decode(wire).is_some());
    let op = json!([{"op":"move_component","id":1,"position":[10,50]},
        {"op":"update_component","id":2,"properties":{"label":"reading"}},
        {"op":"add_circuit","name":"child"}]);
    f.call("simulation_open", json!({})).unwrap();
    let runtime = f.call("simulation_state", json!({})).unwrap();
    f.patch(op.clone(), true).unwrap();
    let error = f
        .patch(json!([op[0],{"op":"remove_component","id":999}]), false)
        .unwrap_err();
    assert_eq!(error.details["op_index"], 1);
    assert_eq!(f.snapshot(), initial);
    assert_eq!(f.call("simulation_state", json!({})).unwrap(), runtime);
    f.patch(op, false).unwrap();
    let changed = f.snapshot();
    let top = &changed["circuits"][0];
    assert_eq!(top["agent_id"], before["agent_id"]);
    assert_eq!(tags(top, "components"), pins);
    assert_eq!(
        top["components"][0]["agent_id"],
        before["components"][0]["agent_id"]
    );
    assert_eq!(
        top["components"][1]["agent_id"],
        before["components"][1]["agent_id"]
    );
    assert_ne!(changed["circuits"][1]["agent_id"], top["agent_id"]);
    let wires = tags(top, "wires");
    assert!(wires.contains(wire));
    assert_eq!(wires.len(), 2);
    assert_eq!(fs::read(&f.path).unwrap(), *SOURCE);
    let remove_id = &top["wires"][0]["id"];
    let removed = &top["wires"][0]["agent_id"];
    f.patch(json!([{"op":"remove_wire","id":remove_id},
        {"op":"add_wire","circuit":1,"from":[200,200],"to":[300,200]},
        {"op":"remove_component","id":2},{"op":"add_component","circuit":1,"kind":"Probe","position":[70,10]},
        {"op":"remove_circuit","id":2},{"op":"add_circuit","name":"child"}]),false).unwrap();
    let new = f.snapshot();
    assert!(!tags(&new["circuits"][0], "wires").contains(removed.as_str().unwrap()));
    assert_ne!(
        new["circuits"][0]["components"][1]["agent_id"],
        before["components"][1]["agent_id"]
    );
    assert_ne!(
        new["circuits"][1]["agent_id"],
        changed["circuits"][1]["agent_id"]
    );
    assert_eq!(
        new["circuits"][0]["components"][0]["agent_id"],
        before["components"][0]["agent_id"]
    );
}
