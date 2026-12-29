use super::{COUNTER, component, native, session};
use serde_json::{Value, json};
use slew_core::{Component, Gate, Kind, Point, Project};

fn changes(capture: &Value) -> Vec<Value> {
    let mut changes = capture["abnormal_changes"].as_array().unwrap().clone();
    for entry in &mut changes {
        // Each independent simulation is assigned its own generations.
        entry.as_object_mut().unwrap().remove("generation");
    }
    changes
}

#[test]
fn c1_nested_capture_matches_full_scan_through_pause_reset_and_restore() {
    let mut project = Project::default();
    let child = project.add("Inverter".into()).unwrap();
    let circuit = &mut project.circuit_mut(child).unwrap().circuit;
    let mut input = component(Kind::Pin, 0, 0);
    input.bits = 2;
    circuit.add_component(input);
    let mut gate = component(Kind::Gate(Gate::Not), 20, 0);
    gate.bits = 2;
    circuit.add_component(gate);
    let mut output = component(Kind::Pin, 20, 0);
    output.bits = 2;
    output.output = true;
    circuit.add_component(output);
    let parent = project.add("Parent".into()).unwrap();
    let part = project.instance(child, Point::new(200, 100)).unwrap();
    let pin = part.ports()[part.interface.ports.iter().position(|p| !p.output).unwrap()];
    let c = &mut project.circuit_mut(parent).unwrap().circuit;
    c.add_component(part);
    let mut input = Component::new(Kind::Pin, pin);
    input.bits = 2;
    c.add_component(input);
    let part = project.instance(parent, Point::new(200, 100)).unwrap();
    let pin = part.ports()[0];
    let c = &mut project.main_circuit_mut().circuit;
    c.add_component(part);
    let mut input = Component::new(Kind::Pin, pin);
    input.pin.three_state = true;
    input.bits = 2;
    input.label = "A".into();
    c.add_component(input);
    let bytes = native(project);
    let run = |mode| {
        let mut sim = session(&bytes);
        sim.call("simulation_open",json!({"capture":{"abnormal_changes":true,"scope":"subtree","mode":mode,"window":1024}})).unwrap();
        sim.act("simulation_set_input", json!({"label":"A","value":3}));
        let saved = sim.call("simulation_checkpoint", json!({})).unwrap();
        let mut evidence = vec![];
        for restart in [false, true] {
            if restart {
                sim.act("simulation_reset", json!({}));
                assert_eq!(sim.state()["capture"]["retained_boundaries"], 1);
                sim.call(
                    "simulation_restore",
                    json!({"checkpoint":saved["checkpoint_id"]}),
                )
                .unwrap();
            }
            sim.act("simulation_set_enabled", json!({"enabled":false}));
            sim.act("simulation_set_input", json!({"label":"A","unknown":true}));
            sim.act("simulation_step", json!({}));
            sim.act("simulation_settle", json!({}));
            sim.act("simulation_set_enabled", json!({"enabled":true}));
            sim.act("simulation_set_input", json!({"label":"A","value":1}));
            let capture = &sim.state()["capture"];
            assert_eq!(capture["scope_instances"], 3);
            assert_eq!(capture["mode"], mode);
            let log = changes(capture);
            assert!(
                log.iter().any(|c| c["path"] == json!([1, 1])
                    && c["issue"] == "e"
                    && c["kind"] == "cleared"),
                "{log:?}"
            );
            assert!(
                log.iter()
                    .any(|c| c["before"] == "11" && c["after"] == "XX")
            );
            evidence.push(log);
        }
        assert_eq!(evidence[0], evidence[1]);
        evidence
    };
    assert_eq!(run("incremental"), run("full_scan"));
}

#[test]
fn c1_sequential_contention_and_width_mismatches_match_full_scan() {
    let mut project = slew_file::parse_native(COUNTER).unwrap();
    let root = &mut project.main_circuit_mut().circuit;
    let mut ground = Component::new(Kind::Ground, root.component(3).unwrap().ports()[0]);
    ground.bits = 4;
    root.add_component(ground);
    let mut wide = component(Kind::Pin, 2000, 0);
    wide.bits = 8;
    root.add_component(wide);
    root.add_component(component(Kind::Led, 2000, 0));
    let bytes = native(project);
    let run = |mode| {
        let mut sim = session(&bytes);
        let result = sim.call("simulation_run",json!({"ticks":32,"capture":{"mode":mode,"abnormal_changes":true,"max_changes":4096}})).unwrap();
        let log = changes(&result["capture"]);
        assert!(
            log.iter()
                .any(|e| e["after"] == "XXXXXXXX" && e["issue"] == "width_mismatch")
        );
        assert!(
            log.iter()
                .any(|e| e["after"] == "X" && e["issue"] == "width_mismatch")
        );
        for kind in ["entered", "changed", "cleared"] {
            assert!(
                log.iter()
                    .any(|e| e["component"] == 3 && e["kind"] == kind && e["issue"] == "e"),
                "{kind}"
            );
        }
        log
    };
    assert_eq!(run("incremental"), run("full_scan"));
}

#[test]
fn c1_recent_merges_old_anomalies_edges_and_frames_once_in_order() {
    let mut project = Project::default();
    let root = &mut project.main_circuit_mut().circuit;
    let mut input = component(Kind::Pin, 0, 0);
    input.pin.three_state = true;
    root.add_component(input);
    root.add_component(component(Kind::Probe, 0, 0));
    root.add_component(component(Kind::Clock, 300, 0));
    let mut sim = session(&native(project));
    sim.act("simulation_set_input", json!({"id":1,"value":0}));
    sim.call("simulation_open",json!({"capture":{"abnormal_changes":true,"window":1,"watch":[1,1],"edge_summary":true,"max_edges":6}})).unwrap();
    for args in [
        json!({"id":1,"unknown":true}),
        json!({"id":1,"value":1}),
        json!({"id":1,"value":0}),
        json!({"id":1,"unknown":true}),
    ] {
        sim.act("simulation_set_input", args);
        sim.act("simulation_tick", json!({}));
    }
    sim.act("simulation_set_input", json!({"id":1,"value":1}));
    let capture = &sim.state()["capture"];
    assert_eq!(capture["window_evicted"], true);
    assert_eq!(capture["scan_truncated"], false);
    assert_eq!(capture["truncated"], true);
    assert_eq!(capture["changes_dropped"], 0);
    assert_eq!(capture["total_abnormal_changes"], 8);
    assert_eq!(capture["abnormal_changes"][0]["tick"], 0);
    assert_eq!(capture["boundaries"][0]["tick"], 4);
    let graph = sim
        .call("simulation_explain", json!({"target":2,"history":"recent"}))
        .unwrap();
    let history = &graph["history"];
    assert_eq!(history["target_transitions"].as_array().unwrap().len(), 4);
    let related = history["related_transitions"].as_array().unwrap();
    assert_eq!(related.len(), 5);
    for (i, entry) in related.iter().enumerate() {
        assert_eq!(entry["tick"], i);
        assert_eq!(entry.get("issue").is_some(), i != 2);
    }
}

#[test]
fn c1_port_cap_reports_complete_scope_and_keeps_only_a_prefix() {
    let mut project = Project::default();
    let child = project.add("Loads".into()).unwrap();
    let circuit = &mut project.circuit_mut(child).unwrap().circuit;
    for _ in 0..256 {
        circuit.add_component(component(Kind::Led, 0, 0));
    }
    for i in 0..65 {
        let part = project.instance(child, Point::new(100 * i, 0)).unwrap();
        project.main_circuit_mut().circuit.add_component(part);
    }
    let mut sim = session(&native(project));
    let result = sim
        .call(
            "simulation_open",
            json!({"capture":{"scope":"subtree","abnormal_changes":true,"max_changes":2}}),
        )
        .unwrap();
    let capture = &result["capture"];
    assert_eq!(capture["scope_instances"], 66);
    assert_eq!(capture["total_ports"], 65 * 256);
    assert_eq!(capture["scanned_ports"], 16384);
    assert_eq!(capture["scan_truncated"], true);
    assert_eq!(capture["window_evicted"], false);
    assert_eq!(capture["total_abnormal_changes"], 16384);
    assert_eq!(capture["changes_dropped"], 16382);
    assert_eq!(capture["abnormal_changes"][0]["path"], json!([1]));
    assert_eq!(capture["abnormal_changes"][1]["component"], 2);
}
