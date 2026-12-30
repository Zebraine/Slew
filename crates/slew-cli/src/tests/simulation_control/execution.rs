use super::memory_project::{memory_project, native};
use super::{Session, Temp, component, open};
use crate::Service;
use serde_json::{Value, json};
use slew_core::{Component, Gate, Kind, Point, Project};
use std::{fs, path::Path};

mod anomalies;
mod edges;
mod electrical;
mod history;
mod outcomes;

fn open_project(bytes: &[u8]) -> Session {
    let temp = Temp::new();
    fs::write(temp.0.join("test.lrs"), bytes).unwrap();
    let mut service = Service::with_root(&temp.0).unwrap();
    let id = open(&mut service, Path::new("test.lrs"));
    Session { service, id, temp }
}

fn session(bytes: &[u8]) -> Session {
    let mut s = open_project(bytes);
    let data = s.call("simulation_open", json!({})).unwrap();
    assert!(data.get("fault") == Some(&Value::Null));
    s
}

#[test]
fn select_an_independent_root_and_keep_it_on_reopen() {
    let mut p = Project::default();
    let child = p.add("Inverter".into()).unwrap();
    let def = &mut p.circuit_mut(child).unwrap().circuit;
    let mut input = component(Kind::Pin, 0, 0);
    input.label = "A".into();
    def.add_component(input);
    def.add_component(component(Kind::Gate(Gate::Not), 20, 0));
    let mut output = component(Kind::Pin, 20, 0);
    output.output = true;
    output.label = "Y".into();
    def.add_component(output);
    let mut s = session(&native(p));
    let snapshot = s.call("project_snapshot", json!({})).unwrap();
    let selected = &snapshot["circuits"][1];
    let opened = s
        .call("simulation_open", json!({"circuit":"Inverter"}))
        .unwrap();
    assert_eq!(opened["main"], snapshot["main"]);
    assert_eq!(
        opened["root"],
        json!({"id":selected["id"],"name":"Inverter"})
    );
    assert_eq!(opened["created"], true);
    s.act("simulation_set_input", json!({"label":"A","value":1}));
    for args in [
        json!({}),
        json!({"circuit":selected["id"]}),
        json!({"circuit":selected["agent_id"]}),
    ] {
        let reopened = s.call("simulation_open", args).unwrap();
        assert_eq!(reopened["created"], false);
    }
    assert!(
        s.call("simulation_open", json!({"circuit":"missing"}))
            .is_err()
    );
    let state = s
        .call("simulation_state", json!({"watch":["A","Y"]}))
        .unwrap();
    assert_eq!(state["root"], opened["root"]);
    assert_eq!(state["watch"][0]["number"], 1);
    assert_eq!(state["watch"][1]["number"], 0);
}

#[test]
fn logical_nets_expose_scoped_ports_tunnels_and_splitter_aliases() {
    let mut s = session(include_bytes!("../../../../../examples/cli/adder.lrs"));
    let saved = s.state();
    let netlist = s.call("project_netlist", json!({})).unwrap();
    let first = &netlist["circuits"][0]["nets"][0];
    assert_eq!(first["bits"], 4);
    assert_eq!(first["endpoints"][0]["label"], "A");
    assert_eq!(first["endpoints"][1]["port_name"], "A");
    assert_eq!(first["endpoints"][1]["role"], "input");
    assert_eq!(
        s.call("project_check", json!({})).unwrap()["summary"]["errors"],
        0
    );
    assert_eq!(s.state(), saved);

    let mut p = Project::default();
    let child = p.add("Split".into()).unwrap();
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    let splitter = component(Kind::Splitter, 200, 100);
    let ports = splitter.ports();
    let mut pin = component(Kind::Pin, 0, 100);
    pin.bits = splitter.bits;
    c.add_component(pin);
    for x in [50, 200] {
        let mut tunnel = component(Kind::Tunnel, x, 100);
        tunnel.bits = splitter.bits;
        tunnel.label = "Data".into();
        c.add_component(tunnel);
    }
    c.add_wire(Point::new(0, 100), Point::new(50, 100));
    c.add_component(splitter);
    let mut out = Component::new(Kind::Pin, ports[1]);
    out.output = true;
    c.add_component(out);
    let instance = p.instance(child, Point::ZERO).unwrap();
    p.main_circuit_mut().circuit.add_component(instance);
    let mut s = session(&native(p));
    let all = s.call("project_netlist", json!({})).unwrap();
    let child = &all["circuits"][1];
    assert_eq!(
        all["circuits"][0]["subcircuits"][0]["target_circuit_id"],
        child["id"]
    );
    let filtered = s
        .call("project_netlist", json!({"circuit":child["agent_id"]}))
        .unwrap();
    assert_eq!(filtered["circuits"], json!([child]));
    let nets = &child["nets"];
    assert_eq!(nets[0]["tunnels"], json!(["Data"]));
    assert_eq!(nets[0]["bits"], 4);
    assert_eq!(nets[0]["endpoints"].as_array().unwrap().len(), 4);
    assert_eq!(nets[1]["bit_ids"][0], nets[0]["bit_ids"][0]);
    let clean = s.call("project_check", json!({"circuit":"Split"})).unwrap();
    assert_eq!(
        clean["summary"],
        json!({"errors":0,"warnings":0}),
        "{clean}"
    );
}

#[test]
fn electrical_findings_distinguish_errors_and_potential_risks() {
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    c.add_component(component(Kind::Ground, 0, 0));
    c.add_component(component(Kind::Power, 0, 0));
    let mut wide = component(Kind::Pin, 100, 0);
    wide.bits = 4;
    c.add_component(wide);
    c.add_component(component(Kind::Led, 100, 0));
    c.add_component(component(Kind::ControlledBuffer, 200, 0));
    let gate = component(Kind::Gate(Gate::Not), 300, 0);
    let ports = gate.ports();
    c.add_component(gate);
    c.add_wire(ports[0], ports[1]);
    let mut s = open_project(&native(p));
    let stopped = s.call("simulation_open", json!({})).unwrap();
    assert_eq!(stopped["limited"], true);
    assert_eq!(stopped["enabled"], false);
    let check = s.call("project_check", json!({})).unwrap();
    assert_eq!(check["ok"], false);
    assert_eq!(check["summary"]["errors"], 2, "{check}");
    for code in [
        "floating_input",
        "width_mismatch",
        "multiple_drivers",
        "unpulled_tri_state",
        "combinational_feedback",
    ] {
        assert!(
            check["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["code"] == code),
            "{check}"
        );
    }
    assert_eq!(s.call("project_check", json!({})).unwrap(), check);
}

#[test]
fn check_identifies_missing_dependency_before_simulation() {
    let (_modules, mut p) = super::action_project::register_file();
    p.plugin_sources[0].path = "absent.wasm".into();
    let mut s = open_project(&native(p));
    let check = s.call("project_check", json!({})).unwrap();
    let missing = &check["diagnostics"][0];
    assert_eq!(missing["code"], "plugin_unavailable");
    assert_eq!(missing["components"], json!([1]));
    let state = s.call("simulation_open", json!({})).unwrap();
    assert!(state.get("fault") == Some(&Value::Null));
    assert_eq!(state["enabled"], true);
    assert_eq!(state["pending_count"], 0);
    assert_eq!(state["probes"][0]["tone"], "error");
}

#[test]
fn vcd_reports_only_changes_in_nested_scopes_and_obeys_publication_limits() {
    let mut s = session(&memory_project());
    let before = s.state();
    for (spec, code) in [
        (json!({"output":"../leak.vcd"}), "path_outside_root"),
        (json!({"output":"bad.vcd","max_samples":2}), "too_large"),
        (
            json!({"output":"bad.vcd","max_samples":100001}),
            "invalid_arguments",
        ),
    ] {
        assert_eq!(
            s.call(
                "simulation_run",
                json!({"watch":["Left/Clk"],"ticks":2,"vcd":spec})
            )
            .unwrap_err()
            .code,
            code
        );
    }
    assert_eq!(s.state(), before);
    assert!(!s.temp.0.join("bad.vcd").exists());
    let request = json!({"ticks":2,"watch":["Left/Clk","Right/Output"],"vcd":{"output":"wave.vcd","max_samples":3}});
    let data = s.call("simulation_run", request.clone()).unwrap();
    let dump = fs::read_to_string(s.temp.0.join("wave.vcd")).unwrap();
    assert_eq!(data["vcd"]["samples"], 3);
    assert_eq!(data["vcd"]["bytes"], dump.len());
    assert!(dump.contains("$scope module Left_1 $end"));
    assert!(dump.contains("$scope module Right_2 $end"));
    assert!(dump.contains("$var wire 8 v1 Output_3_p0_v1 [7:0] $end"));
    assert!(
        dump.ends_with(
            "$enddefinitions $end\n#0\n$dumpvars\n0v0\nb00000000 v1\n$end\n#1\n1v0\n#2\n0v0\n"
        ),
        "{dump}"
    );
    assert_eq!(
        s.call("simulation_run", request).unwrap_err().code,
        "conflict"
    );
    assert_eq!(s.state()["ticks"], 2);
}

#[test]
fn isolated_suites_bound_work_and_preserve_failure_context_across_reset() {
    let mut s = session(&memory_project());
    let initial = s.state();
    let result = s
        .call(
            "simulation_test",
            json!({
                "circuit":"Bank","setup":[{"ram":"Data","fill":"0x11","count":2}],
                "watch":["Clk","Output"],
                "steps":[
                    {"assert_memory":{"target":"Data","words":[17,17]}},
                    {"tick":{"count":24}},
                    {"reset":{}},
                    {"memory_write":{"target":"Data","address":1,"words":[99]}},
                    {"assert_memory":{"target":"Data","address":1,"words":[98]}}
                ]
            }),
        )
        .unwrap();
    let failure = &result["failure"];
    assert_eq!(failure["tick"], 24, "{result}");
    assert_eq!(failure["actual"], json!([99]));
    assert_eq!(failure["recent_trace"].as_array().unwrap().len(), 16);
    for steps in [
        json!([{"run":{"ticks":1000000}},{"tick":{}}]),
        json!(vec![json!({"settle":{}}); 4097]),
        json!([{"tick":{}},{"assert":{"target":"Left/Clk","op":"rising"}}]),
    ] {
        let e = s
            .call(
                "simulation_test",
                json!({"steps":steps,"vcd":{"output":"error.vcd","signals":["Left/Clk"]}}),
            )
            .unwrap_err();
        assert_eq!(e.code, "invalid_arguments", "{e:?}");
        assert!(!s.temp.0.join("error.vcd").exists());
    }
    assert_eq!(s.state(), initial);
}

const COUNTER: &[u8] = include_bytes!("../../../../../examples/cli/counter.lrs");

#[test]
fn run_matches_individual_ticks() {
    let mut one = session(COUNTER);
    let mut batch = session(COUNTER);
    for _ in 0..64 {
        one.call("simulation_tick", json!({})).unwrap();
    }
    let result = batch
        .call("simulation_run", json!({"ticks":64,"include_state":true}))
        .unwrap();
    let mut expected = one.state();
    expected["session_id"] = batch.id.clone().into();
    assert_eq!(result["state"], expected);
    assert_eq!(result["steps"], expected["steps"]);
    assert_eq!(result["ticks"], 64);
    assert_eq!(result["probes"], expected["probes"]);
    assert_eq!(result["stop_reason"], "tick_limit");
    assert!(result.get("matched_condition").is_none());
}

#[test]
fn breakpoints_use_every_settled_boundary_and_validate_before_ticking() {
    let mut s = session(COUNTER);
    let err = s
        .call("simulation_run", json!({"ticks":3,"watch":["Count"]}))
        .unwrap_err();
    assert_eq!(err.code, "ambiguous_target");
    let ids = &err.details["candidates"];
    assert_eq!(ids[0]["id"], 2);
    assert_eq!(ids[1]["label"], "Count");
    let probe = &ids[1]["agent_id"];
    let mut deep = json!({"target":3,"op":"changed"});
    for _ in 0..8 {
        deep = json!({"all":[deep]});
    }
    for args in [
        json!({"ticks":1000001}),
        json!({"ticks":0}),
        json!({"ticks":4097,"sample_every":1,"watch":[3]}),
        json!({"ticks":0,"until":{"op":"eq","target":3}}),
        json!({"ticks":0,"until":{"op":"changed","target":3,"value":0}}),
        json!({"ticks":0,"until":{"op":"gt","target":3,"value":"1X00"}}),
        json!({"ticks":0,"until":{"any":vec![json!({"op":"changed","target":3});65]}}),
        json!({"ticks":0,"until":deep}),
        json!({"watch":[{"label":"Clock","id":1}]}),
    ] {
        assert_eq!(
            s.call("simulation_run", args).unwrap_err().code,
            "invalid_arguments"
        );
    }
    assert_eq!(
        s.call(
            "simulation_run",
            json!({"ticks":0,"until":{"target":{"id":3,"port":42},"op":"changed"}})
        )
        .unwrap_err()
        .code,
        "invalid_target"
    );
    assert_eq!(s.state()["ticks"], 0);
    let until = json!({"all":[
        {"target":probe,"op":"gt","value":"0x2"},
        {"target":{"agent_id":probe},"op":"changed"},
        {"target":3,"op":"ne","value":4},
        {"any":[{"target":"Clock","op":"rising"},{"target":3,"op":"eq","value":0}]}
    ]});
    let run = s
        .call(
            "simulation_run",
            json!({"ticks":10,"until":until,"watch":[" Clock ",{"id":2,"port":"q"},probe],"sample_every":2}),
        )
        .unwrap();
    assert_eq!(run["stop_reason"], "condition_matched");
    assert_eq!(run["matched_condition"], until);
    assert_eq!(run["ticks_advanced"], 5);
    assert_eq!(run["watch"][1]["stored"]["number"], 3);
    assert_eq!(run["watch"][2]["binary"], "0011");
    let trace = run["trace"].as_array().unwrap();
    assert_eq!(trace.len(), 2);
    for (i, words) in [["0", "0001", "0001"], ["0", "0010", "0010"]]
        .into_iter()
        .enumerate()
    {
        assert_eq!(trace[i]["tick"], 2 * (i + 1));
        assert_eq!(trace[i]["relative_tick"], trace[i]["tick"]);
        assert_eq!(trace[i]["values"], json!(words));
        assert_eq!(trace[i]["settled"], true);
        assert!(trace[i]["batch"].is_number());
    }
    assert_eq!(run["deadline"]["matched_leaves"], json!([0, 1, 2, 3]));
    assert_eq!(run["deadline"]["leaves"][1]["previous"]["number"], 2);
    for key in ["state", "wires", "components", "pins", "probes"] {
        assert!(run.get(key).is_none());
    }
    let now = s
        .call(
            "simulation_run",
            json!({"ticks":0,"until":{"target":3,"op":"eq","value":"0b11"}}),
        )
        .unwrap();
    assert_eq!(now["ticks_advanced"], 0);
    let down = s
        .call(
            "simulation_run",
            json!({"ticks":2,"until":{"target":"Clock","op":"falling"}}),
        )
        .unwrap();
    assert_eq!(down["ticks"], 6);
    assert_eq!(down["ticks_advanced"], 1);
}

#[test]
fn exact_unknown_and_error_patterns_and_semantic_input_targets() {
    let mut p = Project::default();
    let root = &mut p.main_circuit_mut().circuit;
    let mut input = component(Kind::Pin, 0, 0);
    input.label = "Bus".into();
    input.bits = 4;
    input.pin.three_state = true;
    root.add_component(input);
    let mut short = component(Kind::Pin, 100, 0);
    short.label = "Short".into();
    root.add_component(short);
    root.add_component(component(Kind::Constant, 150, 0));
    root.add_wire(Point::new(100, 0), Point::new(150, 0));
    let mut s = session(&native(p));
    s.act(
        "simulation_set_input",
        json!({"label":" Bus ","unknown":true}),
    );
    let run = s
        .call(
            "simulation_run",
            json!({"ticks":0,"watch":["Bus","Short"],"until":{"all":[
                {"target":"Bus","op":"eq","value":"XXXX"},
                {"target":"Bus","op":"has_x"},
                {"target":"Short","op":"has_e"},
                {"target":"Short","op":"eq","value":"E"}
            ]}}),
        )
        .unwrap();
    assert_eq!(run["stop_reason"], "condition_matched");
    assert_eq!(run["watch"][1]["tone"], "error");
    s.call(
        "simulation_run",
        json!({"ticks":0,"until":{"target":"Short","op":"has_e"},
        "vcd":{"output":"states.vcd","signals":["Bus","Short"]}}),
    )
    .unwrap();
    let dump = fs::read_to_string(s.temp.0.join("states.vcd")).unwrap();
    assert!(dump.contains("bxxxx v0\nxv1\n"), "{dump}");
    assert!(run["watch"][0]["number"].is_null());
    s.act(
        "simulation_set_input",
        json!({"agent_id":run["watch"][0]["agent_id"],"value":9}),
    );
    let run = s
        .call(
            "simulation_run",
            json!({"ticks":0,"until":{"target":"Bus","op":"is_known"}}),
        )
        .unwrap();
    assert_eq!(run["stop_reason"], "condition_matched");
    assert_eq!(
        s.call("simulation_run", json!({"ticks":1}))
            .unwrap_err()
            .code,
        "no_clocks"
    );
}

#[test]
fn live_memory_is_instance_local_atomic_rooted_and_propagated() {
    let bytes = memory_project();
    let mut s = session(&bytes);
    let before = s.call("project_snapshot", json!({})).unwrap();
    let err = s
        .call("simulation_state", json!({"path":["Bank"]}))
        .unwrap_err();
    assert_eq!(err.code, "ambiguous_target");
    assert_eq!(err.details["path_index"], 0);
    let left = &err.details["candidates"][0]["agent_id"];
    let full = s.call("simulation_state", json!({"path":[left]})).unwrap();
    assert_eq!(full["path"][0]["label"], "Left");
    assert_eq!(full["circuit"]["name"], "Bank");
    assert_eq!(full["probes"][0]["label"], "Output");
    assert_eq!(
        s.call("simulation_state", json!({"watch":["Missing/Output"]}))
            .unwrap_err()
            .code,
        "invalid_path"
    );
    let read = |s: &mut Session| {
        s.call(
            "simulation_memory_read",
            json!({"path":[1],"label":"Data","count":4}),
        )
        .unwrap()
    };
    let write = |s: &mut Session, mut args: Value| {
        args["label"] = "Data".into();
        args["path"] = json!(["Left"]);
        s.call("simulation_memory_write", args)
    };
    write(&mut s, json!({"words":[3,"0xAA",9]})).unwrap();
    write(&mut s, json!({"fill":4,"address":2,"count":2})).unwrap();
    for (args, code) in [
        (json!({"words":[1,256]}), "invalid_arguments"),
        (json!({"address":255,"words":[1,2]}), "invalid_arguments"),
        (json!({"clear":true,"words":[1]}), "invalid_arguments"),
        (json!({"hex_path":"../escape.hex"}), "path_outside_root"),
    ] {
        assert_eq!(write(&mut s, args).unwrap_err().code, code);
    }
    assert_eq!(read(&mut s)["words"], json!([3, 170, 4, 4]));
    write(&mut s, json!({"clear":true})).unwrap();
    assert_eq!(read(&mut s)["nonzero"]["count"], 0);
    fs::write(s.temp.0.join("data.hex"), "v2.0 raw\nAB 2*7 0\n").unwrap();
    s.act("simulation_set_enabled", json!({"enabled":false}));
    let paused = write(&mut s, json!({"hex_path":"data.hex"})).unwrap();
    assert!(paused["pending_count"].as_u64().unwrap() > 0);
    let image = read(&mut s);
    assert_eq!(image["hex"], json!(["0xAB", "0x07", "0x07", "0x00"]));
    assert_eq!(
        image["nonzero"],
        json!({"start":0,"end_exclusive":3,"count":3})
    );
    assert_eq!(
        s.call("simulation_run", json!({"ticks":1}))
            .unwrap_err()
            .code,
        "not_settled"
    );
    s.act("simulation_settle", json!({}));
    let watch = json!(["Left/Output",{"path":[2],"agent_id":image["agent_id"],"port":0}]);
    let projection = s.call("simulation_state", json!({"watch":watch})).unwrap();
    assert_eq!(projection["watch"][0]["number"], 171);
    assert_eq!(projection["watch"][1]["number"], 0);
    assert!(projection.get("wires").is_none());
    let run = s.call("simulation_run",json!({"path":[left],"until":{"target":"Clk","op":"rising"},"ticks":2,"watch":["Output"]})).unwrap();
    assert_eq!(run["ticks"], 1);
    assert_eq!(run["watch"][0], projection["watch"][0]);
    assert_eq!(
        s.call(
            "simulation_memory_read",
            json!({"path":[2],"label":"Code","address":2})
        )
        .unwrap()["words"],
        json!([129])
    );
    assert_eq!(
        s.call(
            "simulation_memory_write",
            json!({"path":[2],"label":"Code","clear":true})
        )
        .unwrap_err()
        .code,
        "read_only"
    );
    assert_eq!(s.call("project_snapshot", json!({})).unwrap(), before);
    assert_eq!(fs::read(s.temp.0.join("test.lrs")).unwrap(), bytes);
}

#[test]
fn w8_run_stops_at_the_first_unsettled_edge_and_preserves_the_limit() {
    let mut p = Project::default();
    let root = &mut p.main_circuit_mut().circuit;
    // Low clock holds the feedback NAND high. The first rising edge makes it oscillate.
    let gate = component(Kind::Gate(Gate::Nand), 200, 100);
    let ports = gate.ports();
    root.add_component(gate);
    root.add_component(Component::new(Kind::Clock, ports[2]));
    root.add_route(ports[0], ports[1], false);
    let mut s = session(&native(p));
    let run = s
        .call(
            "simulation_run",
            json!({"ticks":12,"until":{"target":2,"op":"rising"},"capture":{"watch":[2]}}),
        )
        .unwrap();
    assert_eq!(run["capture"]["retained_boundaries"], 2);
    let boundary = &run["capture"]["boundaries"][1];
    assert_eq!(boundary["relative_tick"], 1);
    assert_eq!(boundary["step"], run["steps"]);
    assert_eq!(boundary["settled"], run["report"]["settled"]);
    assert_eq!(run["fault"]["reason"], "propagation_limit");
    assert_eq!(run["fault"]["path"], json!([]));
    assert!(run["report"]["batches"].as_u64().unwrap() > 1);
    assert_eq!(run["report"]["limited"], true);
    assert_eq!(run["report"]["pending_count"], run["pending_count"]);
    let fault = s
        .call("simulation_step", json!({"report":true}))
        .unwrap_err();
    assert_eq!(fault.details["fault"], run["fault"]);
    assert_eq!(run["stop_reason"], "propagation_limit");
    assert_eq!(run["ticks_advanced"], 1);
    assert_eq!(run["limited"], true);
    assert_eq!(run["enabled"], false);
    assert!(run.get("failure").is_none());
    assert!(run["fault"].get("component").is_none());
    assert!(run.get("deadline").is_none());
    assert_eq!(
        s.call("simulation_run", json!({"ticks":1}))
            .unwrap_err()
            .code,
        "invalid_state"
    );
}

#[test]
fn checkpoint_admission_invalidation_and_fork_edits_are_session_local() {
    let mut s = session(&memory_project());
    assert_eq!(
        s.call("simulation_checkpoint", json!({"label":"字".repeat(129)}))
            .unwrap_err()
            .code,
        "invalid_arguments"
    );
    let saved = s
        .call("simulation_checkpoint", json!({"label":"a"}))
        .unwrap();
    let saved_id = json!({"checkpoint": saved["checkpoint_id"]});
    s.call("simulation_set_enabled", json!({"enabled":false}))
        .unwrap();
    s.call(
        "simulation_memory_write",
        json!({"label":"Data","path":["Left"],"words":[55]}),
    )
    .unwrap();
    for tool in ["simulation_checkpoint", "simulation_fork"] {
        assert_eq!(s.call(tool, json!({})).unwrap_err().code, "not_settled");
    }
    let fork = s.call("simulation_fork", saved_id.clone()).unwrap();
    let parent = std::mem::replace(&mut s.id, fork["session_id"].as_str().unwrap().into());
    assert!(std::sync::Arc::ptr_eq(
        &s.service.sessions[&parent].project,
        &s.service.sessions[&s.id].project
    ));
    assert_eq!(
        s.call("simulation_restore", saved_id.clone())
            .unwrap_err()
            .code,
        "invalid_checkpoint"
    );
    let child_saved = s.call("simulation_checkpoint", json!({})).unwrap();
    assert_eq!(child_saved["checkpoints"], 1);
    let original = s.call("project_snapshot", json!({})).unwrap();
    let root = &original["main"];
    let patch = json!({"dry_run":false,"ops":[{"op":"add_component","circuit":root,"kind":"Pin","position":[800,800]}]});
    assert_eq!(s.call("project_patch", patch).unwrap()["changed"], true);
    assert!(!std::sync::Arc::ptr_eq(
        &s.service.sessions[&parent].project,
        &s.service.sessions[&s.id].project
    ));
    assert_eq!(
        s.call(
            "simulation_restore",
            json!({"checkpoint":child_saved["checkpoint_id"]})
        )
        .unwrap_err()
        .code,
        "invalid_checkpoint"
    );
    s.id = parent;
    assert_eq!(
        s.call("project_snapshot", json!({})).unwrap()["circuits"],
        original["circuits"]
    );
    assert_eq!(
        s.call("simulation_restore", saved_id.clone()).unwrap()["enabled"],
        true
    );
    for count in 2..=32 {
        assert_eq!(
            s.call("simulation_checkpoint", json!({})).unwrap()["checkpoints"],
            count
        );
    }
    let err = s.call("simulation_checkpoint", json!({})).unwrap_err();
    assert_eq!(err.code, "resource_limit");
    assert_eq!(err.details["max_checkpoints"], 32);
    s.call("simulation_open", json!({"circuit":"Bank"}))
        .unwrap();
    let next = s.call("simulation_checkpoint", json!({})).unwrap();
    assert_eq!(next["checkpoints"], 1);
    assert_ne!(next["checkpoint_id"], saved["checkpoint_id"]);
    assert_eq!(
        s.call("simulation_restore", saved_id).unwrap_err().code,
        "invalid_checkpoint"
    );
}

#[test]
fn checkpoint_bytes_include_compressed_ram_even_when_the_image_is_shared() {
    let mut project = Project::default();
    let mut ram = component(Kind::Ram, 300, 100);
    ram.memory.interface = slew_core::MemoryInterface::Separate;
    ram.memory.address_bits = 17;
    let id = project.main_circuit_mut().circuit.add_component(ram);
    let mut s = session(&native(project));
    let empty = s.call("simulation_checkpoint", json!({})).unwrap()["bytes"]
        .as_u64()
        .unwrap();
    fs::write(
        s.temp.0.join("ram.hex"),
        format!("v2.0 raw\n{}", "1 0 ".repeat(65536)),
    )
    .unwrap();
    s.call(
        "simulation_memory_write",
        json!({"id":id,"hex_path":"ram.hex"}),
    )
    .unwrap();
    let saved = s.call("simulation_checkpoint", json!({})).unwrap();
    let bytes = saved["bytes"].as_u64().unwrap();
    assert!(bytes >= empty + 131072 * 8);
    let allowed = (64 * 1024 * 1024 - empty) / bytes;
    assert!(allowed < 31);
    for _ in 1..allowed {
        s.call("simulation_checkpoint", json!({})).unwrap();
    }
    let error = s.call("simulation_checkpoint", json!({})).unwrap_err();
    assert_eq!(error.code, "resource_limit");
    assert_eq!(error.details["bytes"], empty + bytes * allowed);
    assert_eq!(error.details["requested_bytes"], bytes);
    s.call(
        "simulation_restore",
        json!({"checkpoint":saved["checkpoint_id"]}),
    )
    .unwrap();
}

#[test]
fn electrical_witnesses_explain_release_pulls_splitter_aliases_and_defaults() {
    use slew_core::{Arithmetic, Parity, ParityOutput, Pull};
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    for (x, mode) in [
        (0, ParityOutput::ZeroFloating),
        (200, ParityOutput::FloatingOne),
        (200, ParityOutput::ZeroFloating),
    ] {
        let mut gate = component(Kind::Parity(Parity::Even), x, 0);
        gate.parity.output = mode;
        c.add_component(gate);
    }
    c.add_component(component(Kind::Arithmetic(Arithmetic::Adder), 500, 0));
    let splitter = component(Kind::Splitter, 800, 0);
    let branch = splitter.ports()[1];
    c.add_component(splitter);
    c.add_component(Component::new(Kind::Led, branch));
    let mut pull = component(Kind::PullResistor, 800, 0);
    pull.bus.pull = Pull::One;
    c.add_component(pull);
    c.add_component(Component::new(Kind::PullResistor, branch));
    let mut s = open_project(&native(p));
    let compact = s.call("project_check", json!({})).unwrap();
    assert_eq!(compact["ok"], true, "{compact}");
    assert!(
        compact["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d.get("endpoints").is_none())
    );
    let data = s.call("project_check", json!({"detail":"ports"})).unwrap();
    let ds = data["diagnostics"].as_array().unwrap();
    assert_eq!(
        ds.iter()
            .filter(|d| d["code"] == "unpulled_tri_state")
            .count(),
        2,
        "{data}"
    );
    let find = |code: &str| ds.iter().find(|d| d["code"] == code).unwrap();
    assert_eq!(
        find("implicit_input_default")["endpoints"][0]["routing_port"],
        "cin"
    );
    let a = &find("conditional_contention")["aliases"][0];
    assert_eq!(a["drivers"].as_array().unwrap().len(), 2);
    assert!(
        a["drivers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["release_capability"] == "possible" && v.get("can_release").is_none())
    );
    let pulls = find("opposing_pulls");
    assert_eq!(pulls["aliases"][0]["pulls"].as_array().unwrap().len(), 2);
    assert_eq!(pulls["aliases"][0]["sinks"][0]["component_id"], 6);
    assert_eq!(pulls["bit_indices"], json!([0]));
    assert!(pulls["endpoints"][0]["agent_id"].is_string());
    assert_eq!(pulls["endpoints"][0]["position"], json!([800, 0]));
}

#[test]
fn w8_required_deadlines_trace_windows_and_filtered_results_preserve_case_identity() {
    let mut s = session(&memory_project());
    let watch = json!([{"label":"Clk","port":"OUT"}]);
    let until = json!({"all":[{"target":"Clk","op":"is_known"},{"target":"Clk","op":"has_e"}]});
    let mut run = json!({"run":{"ticks":3,"until":until,"require_match":false}});
    let case =
        |step: &Value| json!({"circuit":"Bank","steps":[step],"watch":watch,"trace_window":2});
    let optional = s.call("simulation_test", case(&run)).unwrap();
    assert_eq!(optional["passed"], true);
    let deadline = &optional["deadlines"][0];
    assert_eq!(deadline["expired"], true);
    assert_eq!(deadline["matched_leaves"], json!([0]));
    assert_eq!(deadline["leaves"][1]["observed"]["number"], 1);
    run["run"].as_object_mut().unwrap().remove("require_match");
    let required = s.call("simulation_test", case(&run)).unwrap();
    assert_eq!(required["passed"], false);
    assert_eq!(required["failure"]["deadline"]["matched"], false);
    assert_eq!(
        required["failure"]["recent_trace"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(required["failure"]["recent_trace"][0]["relative_tick"], 2);
    let pass = case(
        &json!({"run":{"ticks":3,"until":{"target":"Clk","op":"rising"},"require_match":true}}),
    );
    let matched = s.call("simulation_test", pass.clone()).unwrap();
    assert_eq!(matched["deadlines"][0]["matched"], true);
    assert_eq!(matched["ticks"], 1);
    let batch = s
        .call(
            "simulation_batch",
            json!({"cases":[pass,case(&run),pass],"jobs":1,"fail_fast":true,"results":"failures"}),
        )
        .unwrap();
    assert_eq!(batch["cases"].as_array().unwrap().len(), 1);
    assert_eq!(batch["cases"][0]["index"], 1);
    assert_eq!(batch["cases"][0]["failure"], required["failure"]);
    assert_eq!(batch["passed_count"], 1);
    assert_eq!(batch["failed_count"], 1);
    assert_eq!(batch["skipped_count"], 1);
    let mem = s
        .call(
            "simulation_test",
            case(&json!({"assert_memory":{"target":"Data","words":[0,0,42]}})),
        )
        .unwrap();
    assert_eq!(mem["failure"]["address"], 2);
    let err = s
        .call(
            "simulation_test",
            case(&json!({"assert":{"target":"Clk","op":"eq","value":4}})),
        )
        .unwrap_err();
    assert_eq!(err.details["resolved_target"]["port_name"], "out");
    assert_eq!(err.details["recent_trace"][0]["tick"], 0);
    let result = s
        .call(
            "simulation_run",
            json!({"watch":["Left/Clk"],"ticks":5,"trace_window":2}),
        )
        .unwrap();
    assert_eq!(result["trace"][0]["tick"], 4);
    assert_eq!(result["trace"][1]["relative_tick"], 5);
}

#[test]
fn cycle_witnesses_separate_groups_and_report_coverage() {
    let mut p = Project::default();
    let child = p.add("Child".into()).unwrap();
    let instance = p.instance(child, slew_core::Point::new(500, 0)).unwrap();
    let c = &mut p.main_circuit_mut().circuit;
    c.add_component(instance);
    c.add_component(component(Kind::Register, 700, 0));
    let mut wide = component(Kind::Pin, 800, 0);
    wide.bits = 4;
    c.add_component(wide);
    c.add_component(component(Kind::Gate(Gate::Not), 800, 0));
    let gate = component(Kind::Gate(Gate::Not), 0, 0);
    let ports = gate.ports();
    c.add_component(gate);
    c.add_wire(ports[0], ports[1]);
    let gate = component(Kind::Gate(Gate::Not), 0, 100);
    let mut opposite = Component::new(gate.kind, gate.ports()[1]);
    opposite.facing = slew_core::Facing::West;
    c.add_component(gate);
    c.add_component(opposite);
    let mut s = open_project(&native(p));
    for detail in ["cycles", "all"] {
        let r = s.call("project_check", json!({"detail":detail})).unwrap();
        let cycles = r["cycles"].as_array().unwrap();
        assert_eq!(cycles.len(), 2);
        assert_ne!(cycles[0]["components"], cycles[1]["components"]);
        assert!(
            cycles
                .iter()
                .any(|c| c["path"].as_array().unwrap().len() == 2)
        );
        for cycle in cycles {
            let path = cycle["path"].as_array().unwrap();
            for (i, edge) in path.iter().enumerate() {
                let next = &path[(i + 1) % path.len()];
                assert_eq!(edge["to"]["component"], next["from"]["component"]);
                assert_eq!(edge["from"]["net_id"], edge["to"]["net_id"]);
                assert_eq!(edge["from"]["port"], 0);
                assert_eq!(edge["to"]["port"], 1);
                assert_eq!(edge["to"]["bit"], 0);
            }
        }
        for kind in ["state", "subcircuit"] {
            assert!(
                r["boundaries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|b| b["kind"] == kind)
            );
        }
        assert_eq!(r["coverage_gaps"][0]["kind"], "width_mismatch");
    }
}

#[test]
fn w8_subtree_issues_keep_watches_and_select_child_state_without_advancing() {
    let mut p = Project::default();
    let id = p.add("Child".into()).unwrap();
    let child = &mut p.circuit_mut(id).unwrap().circuit;
    let mut bus = component(Kind::Constant, 0, 0);
    bus.bits = 4;
    child.add_component(bus);
    child.add_component(component(Kind::Led, 0, 0));
    let mut unit = p.instance(id, Point::new(300, 0)).unwrap();
    unit.label = "U".into();
    let root = &mut p.main_circuit_mut().circuit;
    let instance = root.add_component(unit);
    let led = root.add_component(component(Kind::Led, 100, 0));
    let clk = root.add_component(component(Kind::Clock, 200, 0));
    let mut s = session(&native(p));
    let obs = json!({"issues":["width_mismatch","x","e"],"scope":"subtree","limit":100});
    let state = s
        .call(
            "simulation_state",
            json!({"watch":[clk,led,clk],"observe":obs}),
        )
        .unwrap();
    assert_eq!(state["watch"][0], state["watch"][2]);
    assert_eq!(state["watch"][1]["id"], led);
    let issues = state["issues"].as_array().unwrap();
    assert!(
        issues
            .iter()
            .any(|v| v["issue"] == "x" && v["path"] == json!([]))
    );
    assert_eq!(
        issues
            .iter()
            .filter(|v| v["path"] == json!([instance]) && v["issue"] == "width_mismatch")
            .count(),
        2
    );
    assert!(
        !issues
            .iter()
            .any(|v| v["issue"] == "x" && v["path"] == json!([instance]))
    );
    let mut page = obs.clone();
    page["limit"] = 1.into();
    for (offset, entry) in issues.iter().enumerate() {
        let result = s.call("simulation_state", json!({"observe":page})).unwrap();
        assert_eq!(result["issues"], json!([entry]));
        let info = &result["observation"];
        assert_eq!(info["returned"], 1);
        assert!(info.get("offset").is_none() && info.get("next_offset").is_none());
        if offset + 1 < issues.len() {
            page["cursor"] = info["next_cursor"].as_str().unwrap().into();
            page["issues"] = json!(["e", "x", "x", "width_mismatch"]);
        } else {
            assert!(info.get("next_cursor").is_none());
        }
        assert_eq!(
            result["observation"]["truncated"],
            offset + 1 < issues.len()
        );
    }
    for op in ["simulation_step", "simulation_settle"] {
        let r = s.call(op, json!({"observe":obs,"report":true})).unwrap();
        assert_eq!(r["report"]["batches"], 0);
        assert_eq!(r["state"]["ticks"], 0);
        assert_eq!(r["issues"], state["issues"]);
    }
    let run = s
        .call(
            "simulation_run",
            json!({"path":["U"],"ticks":1,"include_state":true,"observe":obs}),
        )
        .unwrap();
    assert_eq!(run["state"]["circuit"]["name"], "Child");
    assert_eq!(run["state"]["components"].as_array().unwrap().len(), 2);
    assert_eq!(run["issues"][0]["path"], json!([instance]));
    assert!(run["report"]["batches"].as_u64().unwrap() > 0);
}

#[test]
fn b3_render_ram_window_changes_only_the_selected_snapshot() {
    let mut p = Project::default();
    let child = p.add("Bank".into()).unwrap();
    let bank = &mut p.circuit_mut(child).unwrap().circuit;
    let mut ram = component(Kind::Ram, 200, 100);
    ram.label = "Data".into();
    ram.bits = 8;
    ram.memory.address_bits = 8;
    ram.memory.interface = slew_core::MemoryInterface::Separate;
    let mut address = Component::new(Kind::Constant, ram.ports()[1]);
    address.bits = 8;
    address.constant = 0x0D;
    bank.add_component(ram);
    bank.add_component(address);
    let mut pc = component(Kind::Constant, 300, 100);
    pc.label = "PC".into();
    pc.bits = 8;
    pc.constant = 0x0B;
    bank.add_component(pc);
    bank.add_component(component(Kind::Clock, 400, 100));
    for (x, name) in [(0, "Left"), (300, "Right")] {
        let mut instance = p.instance(child, Point::new(x, 0)).unwrap();
        instance.label = name.into();
        p.main_circuit_mut().circuit.add_component(instance);
    }
    let mut sim = session(&native(p));
    sim.call("simulation_run", json!({"ticks":3})).unwrap();
    let window = json!([{"target":{"id":1},"address":0}]);
    let render = |s: &mut Session, path: &str, views: Option<&Value>| {
        let mut args = json!({"instance_path":[path],"output":"ram.png","force":true,"zoom":3,
            "focus":{"components":[{"id":1}]}});
        if let Some(v) = views {
            args["memory_views"] = v.clone();
        }
        s.call("project_render", args).unwrap()
    };
    let empty = render(&mut sim, "Left", Some(&window));
    let plain = render(&mut sim, "Left", None);
    sim.call(
        "simulation_memory_write",
        json!({"path":["Left"],"label":"Data","address":7,"words":[171]}),
    )
    .unwrap();
    sim.act("simulation_set_enabled", json!({"enabled":false}));
    let watch = json!({"path":["Left"],"watch":[{"label":"Data","port":"addr"},"PC"]});
    let before = sim.call("simulation_state", watch.clone()).unwrap();
    let read = json!({"path":["Left"],"label":"Data","count":16});
    let memory = sim.call("simulation_memory_read", read.clone()).unwrap();
    let agent = &memory["agent_id"];
    assert_eq!(memory["words"][7], 171);
    assert_eq!(before["watch"][0]["number"], 13);
    assert_eq!(before["watch"][1]["number"], 11);
    let frame = render(&mut sim, "Left", Some(&window));
    assert_eq!(frame["ticks"], 3);
    assert_ne!(frame["sha256"], empty["sha256"]);
    assert_ne!(frame["sha256"], plain["sha256"]);
    assert_eq!(
        frame,
        render(
            &mut sim,
            "Left",
            Some(&json!([{"target":{"agent_id":agent},"address":0}]))
        )
    );
    assert_eq!(empty, render(&mut sim, "Right", Some(&window)));
    assert_eq!(plain, render(&mut sim, "Left", None));
    for views in [
        json!(null),
        json!([]),
        json!([[{"id":1},0]]),
        json!([{"target":[1],"address":0}]),
        json!([{"target":{"id":2},"address":0}]),
        json!([{"target":{"id":1},"address":256}]),
        json!([{"target":{"id":1},"address":null}]),
        json!([{"target":{"id":1},"address":-1}]),
        json!([{"target":{"id":1},"address":0,"unexpected":1}]),
        json!([{"target":{"id":1},"address":1},{"target":{"agent_id":agent},"address":2}]),
    ] {
        assert_eq!(
            sim.call(
                "project_render",
                json!({"instance_path":["Left"],"memory_views":views,"output":"bad.png"})
            )
            .unwrap_err()
            .code,
            "invalid_arguments"
        );
    }
    for mut args in [
        json!({}),
        json!({"include_simulation":false}),
        json!({"appearance":true,"instance_path":["Left"]}),
    ] {
        args["memory_views"] = window.clone();
        args["output"] = "bad.png".into();
        assert_eq!(
            sim.call("project_render", args).unwrap_err().code,
            "invalid_arguments"
        );
    }
    assert!(!sim.temp.0.join("bad.png").exists());
    assert_eq!(before, sim.call("simulation_state", watch).unwrap());
    assert_eq!(memory, sim.call("simulation_memory_read", read).unwrap());
}
