use super::{COUNTER, component, memory_project, native, session};
use serde_json::{Value, json};
use slew_core::{Arithmetic, Gate, Kind, Point, Project};

#[test]
fn w9_select_a_unique_signal_or_return_every_candidate() {
    let mut p = Project::default();
    let mut multi = vec![];
    let mut single = vec![];
    for n in [1, 2] {
        let id = p.add(format!("Child{n}")).unwrap();
        for y in 0..n {
            let mut pin = component(Kind::Pin, 0, 50 * y);
            pin.output = true;
            p.circuit_mut(id).unwrap().circuit.add_component(pin);
        }
        let instance = p.instance(id, Point::new(n * 300, 0)).unwrap();
        let id = p.main_circuit_mut().circuit.add_component(instance);
        if n == 1 {
            single.push(id)
        } else {
            multi.push(id)
        }
    }
    let c = &mut p.main_circuit_mut().circuit;
    for kind in [
        Kind::Arithmetic(Arithmetic::Adder),
        Kind::Counter,
        Kind::Splitter,
        Kind::Ram,
    ] {
        multi.push(c.add_component(component(kind, multi.len() as i32 * 400, 400)));
    }
    for kind in [
        Kind::Pin,
        Kind::Probe,
        Kind::Gate(Gate::Not),
        Kind::Register,
    ] {
        single.push(c.add_component(component(kind, single.len() as i32 * 400, 800)));
    }
    let mut sim = session(&native(p.clone()));
    let state = sim
        .call("simulation_state", json!({"watch":single}))
        .unwrap();
    assert_eq!(state["watch"].as_array().unwrap().len(), single.len());
    for id in multi {
        let part = p.main_circuit().circuit.component(id).unwrap();
        let err = sim
            .call("simulation_explain", json!({"target":id}))
            .unwrap_err();
        assert_eq!(err.code, "ambiguous_target");
        let ports = err.details["candidates"].as_array().unwrap();
        assert_eq!(ports.len(), part.local_ports().len());
        for (index, port) in ports.iter().enumerate() {
            assert_eq!(
                *port,
                json!({"index":index,"name":part.port_name(index),"bits":part.port_width(index),"role":part.port_role(index)})
            );
        }
        let explicit = sim
            .call("simulation_explain", json!({"target":{"id":id,"port":0}}))
            .unwrap();
        assert_eq!(explicit["resolved_target"]["port"], 0);
    }
}

#[test]
fn w9_selection_preserves_deadline_leaves_and_prioritizes_explicit_targets() {
    let mut sim = session(COUNTER);
    let until = json!({"all":[{"target":1,"op":"has_e"},{"target":1,"op":"is_known"},{"target":3,"op":"has_x"}]});
    let mut test = |options: Value| {
        sim.call("simulation_test",json!({
        "steps":[{"run":{"ticks":2,"until":until}}],"watch":[3,1],"explain_on_failure":options
    })).unwrap()
    };
    let strict = test(json!(true));
    let failure = &strict["failure"];
    assert_eq!(failure["explanation_stop"], "ambiguous_deadline_leaves");
    assert_eq!(
        failure["explanation_candidates"],
        json!([{"index":0,"target":1},{"index":2,"target":3}])
    );
    assert!(failure.get("explanation").is_none());
    for (options, expected) in [
        (json!({"selection":"first_unmatched_leaf"}), 1),
        (json!({"target":3,"selection":"first_unmatched_leaf"}), 3),
        (json!({"target":2}), 0),
    ] {
        let case = test(options);
        assert_eq!(case["watch"], strict["watch"]);
        let other = &case["failure"];
        assert_eq!(other["deadline"], failure["deadline"]);
        if expected == 0 {
            assert_eq!(other["explanation_error"]["code"], "ambiguous_target");
        } else {
            assert_eq!(
                other["explanation"]["resolved_target"]["component"]["id"],
                expected
            );
        }
    }
}

#[test]
fn w9_non_signal_failures_require_one_watch_or_an_explicit_target() {
    let mut sim = session(&memory_project());
    for (watch, stop) in [
        (json!([]), json!("no_signal_target")),
        (json!(["Left/Clk"]), Value::Null),
        (
            json!(["Left/Clk", "Right/Clk"]),
            json!("ambiguous_watch_targets"),
        ),
    ] {
        let case = sim.call("simulation_test", json!({"watch":watch,"steps":[{"assert_memory":{"target":"Left/Data","words":[4]}}],"explain_on_failure":true})).unwrap();
        let failure = &case["failure"];
        assert_eq!(failure["address"], 0);
        assert_eq!(failure["explanation_stop"], stop);
        assert_eq!(failure["explanation"].is_object(), stop.is_null());
    }
}

#[test]
fn w9_capture_options_are_strict_and_rejections_are_atomic() {
    let mut sim = session(COUNTER);
    let initial = sim.state();
    assert!(initial.get("capture").is_none());
    let explain = sim
        .call("simulation_explain", json!({"target":3,"history":"recent"}))
        .unwrap();
    assert_eq!(explain["history"]["capture_enabled"], false);
    assert_eq!(explain["history"]["target_transitions"], json!([]));
    for config in [
        json!(null),
        json!({}),
        json!([]),
        json!({"watch":[]}),
        json!({"watch":[1],"window":0}),
        json!({"watch":[1],"window":1025}),
        json!({"abnormal_changes":true,"mode":"slow"}),
        json!({"abnormal_changes":true,"mode":null}),
        json!({"watch":[1],"scope":"all"}),
        json!({"watch":[1],"extra":true}),
        json!({"watch":[1],"path":null}),
        json!({"watch":[1],"max_changes":4097}),
        json!({"abnormal_changes":true,"max_changes":0}),
        json!({"abnormal_changes":null}),
        json!({"watch":vec![3;257]}),
    ] {
        for (tool, mut args) in [
            ("simulation_open", json!({})),
            ("simulation_run", json!({"ticks":2})),
            ("simulation_test", json!({"steps":[{"tick":{}}]})),
            (
                "simulation_batch",
                json!({"cases":[{"steps":[{"tick":{}}]}]}),
            ),
        ] {
            args["capture"] = config.clone();
            assert_eq!(
                sim.call(tool, args).unwrap_err().code,
                "invalid_arguments",
                "{tool} {config}"
            );
        }
    }
    for (tool, args) in [
        ("simulation_explain", json!({"target":3,"history":"all"})),
        ("simulation_explain", json!({"target":3,"history":null})),
        (
            "simulation_explain",
            json!({"target":3,"selection":"strict"}),
        ),
        (
            "simulation_test",
            json!({"steps":[{"tick":{}}],"explain_on_failure":{"selection":"first"}}),
        ),
        (
            "simulation_batch",
            json!({"cases":[{"steps":[{"tick":{}}],"explain_on_failure":{"history":"all"}}]}),
        ),
    ] {
        assert_eq!(sim.call(tool, args).unwrap_err().code, "invalid_arguments");
    }
    assert_eq!(
        sim.call("simulation_run", json!({"capture":{"watch":[2]}}))
            .unwrap_err()
            .code,
        "ambiguous_target"
    );
    assert_eq!(sim.state(), initial);
}

#[test]
fn w9_explanation_distinguishes_rom_storage_and_plugin_diagnostics() {
    use crate::tests::simulation_control::action_project::register_file;
    let mut p = Project::default();
    let kinds = [
        (Kind::Rom, "rom"),
        (Kind::PlaRom, "rom"),
        (Kind::Ram, "storage"),
        (Kind::Register, "storage"),
        (Kind::Random, "storage"),
    ];
    for (i, (kind, _)) in kinds.iter().enumerate() {
        p.main_circuit_mut()
            .circuit
            .add_component(component(*kind, i as i32 * 500, 100));
    }
    let mut sim = session(&native(p));
    for (i, (_, stop)) in kinds.iter().enumerate() {
        let graph = sim
            .call(
                "simulation_explain",
                json!({"target":{"id":i+1,"port":0},"bits":[0]}),
            )
            .unwrap();
        assert_eq!(graph["nodes"][1]["stop"], *stop);
    }
    let (_modules, project) = register_file();
    let mut sim = session(&native(project));
    assert_eq!(
        sim.call("simulation_explain", json!({"target":1}))
            .unwrap_err()
            .code,
        "ambiguous_target"
    );
    let config = json!({"watch":[3]});
    sim.call("simulation_open", json!({"capture":config}))
        .unwrap();
    sim.act(
        "simulation_plugin_action",
        json!({"id":1,"action":"write","argument":"1 FF"}),
    );
    let graph = sim
        .call(
            "simulation_explain",
            json!({"target":3,"history":"recent","bits":[0]}),
        )
        .unwrap();
    assert_eq!(graph["nodes"][1]["stop"], "opaque_plugin");
    assert_eq!(
        graph["history"]["target_transitions"][0]["after"],
        format!("{:032b}", 255)
    );
    let error = sim
        .call(
            "simulation_test",
            json!({"capture":config,"explain_on_failure":{"target":3,"history":"recent"},"steps":[
        {"plugin_action":{"target":1,"action":"write","argument":"0 FF"}}]}),
        )
        .unwrap_err();
    assert_eq!(error.details["fault"]["reason"], "plugin");
    assert_eq!(error.details["capture"]["retained_boundaries"], 2);
    assert_eq!(
        error.details["explanation"]["history"]["capture_enabled"],
        true
    );
}

#[test]
fn w9_history_is_read_only_tracks_every_tick_and_follows_checkpoints() {
    let mut sim = session(COUNTER);
    let request = json!({"target":3,"history":"recent"});
    let watch = json!([3,{"id":2,"port":"q"},3]);
    let initial = sim
        .call(
            "simulation_open",
            json!({"capture":{"window":3,"watch":watch}}),
        )
        .unwrap();
    assert_eq!(initial["capture"]["retained_boundaries"], 1);
    let empty = sim.call("simulation_explain", request.clone()).unwrap();
    assert_eq!(empty["history"]["capture_enabled"], true);
    assert_eq!(empty["history"]["target_transitions"], json!([]));
    let report = sim
        .call(
            "simulation_run",
            json!({"ticks":5,"until":{"target":1,"op":"rising"},"sample_every":2,"watch":[3]}),
        )
        .unwrap();
    assert_eq!(report["ticks_advanced"], 1);
    assert_eq!(report["deadline"]["leaves"][0]["previous"]["binary"], "0");
    let report = sim.call("simulation_run", json!({"ticks":4})).unwrap();
    let capture = &report["capture"];
    assert_eq!(capture["truncated"], true);
    assert_eq!(capture["retained_boundaries"], 3);
    for (i, b) in capture["boundaries"].as_array().unwrap().iter().enumerate() {
        assert_eq!(b["tick"], i + 3);
        assert_eq!(b["relative_tick"], i + 2);
        assert_eq!(b["generation"], capture["boundaries"][0]["generation"]);
        assert_eq!(b["values"][0], b["values"][2]);
        assert_eq!(b["settled"], true);
    }
    let before = sim.state();
    let graph = sim.call("simulation_explain", request.clone()).unwrap();
    let h = &graph["history"];
    assert_eq!(h["evidence"], "bounded_committed_history");
    assert_eq!(h["target_transitions"].as_array().unwrap().len(), 2);
    assert_eq!(h["target_transitions"][0]["tick"], 3);
    assert_eq!(h["target_transitions"][0]["change_kind"], "changed");
    assert_eq!(h["target_transitions"][1]["step"], before["steps"]);
    assert_eq!(h["related_transitions"][1]["component"], 2);
    assert_eq!(h["related_transitions"][1]["after"], "0011");
    assert_eq!(
        h["related_transitions"][1]["node_ids"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert!(
        sim.call("simulation_explain", json!({"target":3,"history":"none"}))
            .unwrap()
            .get("history")
            .is_none()
    );
    assert_eq!(sim.state(), before);
    let saved = sim.call("simulation_checkpoint", json!({})).unwrap();
    let seed = json!({"checkpoint":saved["checkpoint_id"]});
    let reset = sim.act("simulation_reset", json!({}));
    let baseline = &reset["state"]["capture"];
    assert_eq!(baseline["truncated"], false);
    assert_eq!(baseline["retained_boundaries"], 1);
    assert_eq!(baseline["boundaries"][0]["tick"], 0);
    assert_eq!(baseline["boundaries"][0]["step"], 0);
    assert_ne!(
        baseline["boundaries"][0]["generation"],
        capture["boundaries"][0]["generation"]
    );
    sim.act("simulation_tick", json!({}));
    assert_eq!(sim.state()["capture"]["retained_boundaries"], 2);
    let fork = sim.call("simulation_fork", seed.clone()).unwrap();
    let parent = std::mem::replace(&mut sim.id, fork["session_id"].as_str().unwrap().into());
    assert_eq!(sim.state()["capture"], *capture);
    sim.act("simulation_tick", json!({}));
    sim.id = parent;
    sim.call("simulation_open", json!({"capture":{"watch":[1]}}))
        .unwrap();
    sim.call("simulation_restore", seed).unwrap();
    assert_eq!(sim.state()["capture"], *capture);
    assert_eq!(sim.call("simulation_explain", request).unwrap(), graph);
}

#[test]
fn w9_watchless_capture_tracks_mask_changes_clearance_width_and_clocks() {
    let mut p = Project::default();
    let root = &mut p.main_circuit_mut().circuit;
    let mut input = component(Kind::Pin, 0, 0);
    input.bits = 2;
    input.pin.three_state = true;
    root.add_component(input);
    let mut other = component(Kind::Pin, 100, 0);
    other.bits = 2;
    root.add_component(other);
    root.add_wire(Point::ZERO, Point::new(100, 0));
    let mut free = component(Kind::Pin, 200, 0);
    free.pin.three_state = true;
    root.add_component(free);
    let mut wide = component(Kind::Pin, 300, 0);
    wide.bits = 4;
    root.add_component(wide);
    root.add_component(component(Kind::Led, 300, 0));
    root.add_component(component(Kind::Clock, 400, 0));
    root.add_component(component(Kind::Ground, 500, 0));
    root.add_wire(Point::new(400, 0), Point::new(500, 0));
    let mut sim = session(&native(p));
    let open = sim
        .call(
            "simulation_open",
            json!({"capture":{"abnormal_changes":true}}),
        )
        .unwrap();
    assert!(
        open["capture"]["abnormal_changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["issue"] == "width_mismatch" && c["before"].is_null())
    );
    sim.act("simulation_set_input", json!({"id":3,"unknown":true}));
    sim.act("simulation_set_input", json!({"id":3,"value":1}));
    for value in [1, 2, 0] {
        sim.act("simulation_set_input", json!({"id":1,"value":value}));
    }
    let report = sim.call("simulation_run", json!({"ticks":2})).unwrap();
    let capture = &report["capture"];
    assert_eq!(capture["watch"], json!([]));
    let changes = capture["abnormal_changes"].as_array().unwrap();
    let port = |id| {
        changes
            .iter()
            .filter(|c| c["component"] == id)
            .collect::<Vec<_>>()
    };
    let bus = port(1);
    assert_eq!(bus.len(), 3);
    assert_eq!(bus[0]["kind"], "entered");
    assert_eq!(bus[1]["kind"], "changed");
    assert_eq!(bus[1]["before"], "0E");
    assert_eq!(bus[1]["after"], "E0");
    assert_eq!(bus[2]["kind"], "cleared");
    assert_eq!(port(3)[0]["issue"], "x");
    assert_eq!(port(3)[1]["kind"], "cleared");
    assert_eq!(port(6)[0]["tick"], 1);
    assert_eq!(port(6)[1]["kind"], "cleared");
    let graph = sim
        .call("simulation_explain", json!({"target":1,"history":"recent"}))
        .unwrap();
    assert_eq!(graph["history"]["target_transitions"][1]["issue"], "e");
    assert_eq!(graph["history"]["related_transitions"][0]["component"], 2);
    assert_eq!(
        graph["history"]["related_transitions"][0]["change_kind"],
        "entered"
    );
    assert_eq!(sim.state()["capture"], *capture);
    let capped = sim
        .call(
            "simulation_open",
            json!({"capture":{"abnormal_changes":true,"max_changes":1}}),
        )
        .unwrap();
    assert_eq!(capped["capture"]["truncated"], true);
    assert_eq!(
        capped["capture"]["abnormal_changes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn w9_manual_propagation_and_scoped_memory_record_actual_boundaries() {
    let mut p = Project::default();
    let root = &mut p.main_circuit_mut().circuit;
    root.add_component(component(Kind::Pin, 0, 0));
    root.add_component(component(Kind::Gate(Gate::Not), 20, 0));
    let mut sim = session(&native(p));
    sim.call("simulation_open", json!({"capture":{"watch":[1,2]}}))
        .unwrap();
    sim.act("simulation_set_enabled", json!({"enabled":false}));
    for command in ["simulation_step", "simulation_settle"] {
        sim.act(
            "simulation_set_input",
            json!({"id":1,"value":u8::from(command=="simulation_step")}),
        );
        let pending = sim.state();
        let before = pending["capture"]["boundaries"]
            .as_array()
            .unwrap()
            .last()
            .unwrap();
        assert_eq!(before["pending"], true);
        assert_eq!(before["step"], pending["steps"]);
        let graph = sim
            .call("simulation_explain", json!({"target":2,"history":"recent"}))
            .unwrap();
        assert_eq!(graph["pending"], true);
        assert_eq!(pending, sim.state());
        sim.act(command, json!({}));
    }
    assert_eq!(sim.state()["capture"]["retained_boundaries"], 5);
    let mut sim = session(&memory_project());
    let run = sim.call("simulation_run",json!({"ticks":1,"path":["Left"],"capture":{"watch":["Output","Clk"],"abnormal_changes":true}})).unwrap();
    assert_eq!(run["capture"]["watch"][0]["path"], json!([1]));
    sim.call(
        "simulation_memory_write",
        json!({"label":"Data","path":["Left"],"words":[15]}),
    )
    .unwrap();
    let graph = sim
        .call(
            "simulation_explain",
            json!({"target":"Left/Output","history":"recent"}),
        )
        .unwrap();
    assert_eq!(
        graph["history"]["target_transitions"][0]["after"],
        "00001111"
    );
    let subtree = sim
        .call(
            "simulation_open",
            json!({"capture":{"scope":"subtree","abnormal_changes":true}}),
        )
        .unwrap();
    assert_eq!(
        subtree["capture"]["scanned_ports"].as_u64().unwrap(),
        2 * run["capture"]["scanned_ports"].as_u64().unwrap()
    );
}

#[test]
fn w9_isolated_case_captures_before_disposal_and_overrides_batch_defaults() {
    let mut sim = session(COUNTER);
    let before = sim.state();
    let steps = json!([{"run":{"ticks":3}},{"assert":{"target":3,"op":"eq","value":0}}]);
    let mut spec =
        json!({"steps":steps,"capture":{"watch":[3,1]},"explain_on_failure":{"history":"recent"}});
    let test = sim.call("simulation_test", spec.clone()).unwrap();
    spec.as_object_mut().unwrap().remove("steps");
    spec["cases"] = json!([{"steps":steps},{"steps":steps,"capture":{"abnormal_changes":true}}]);
    let batch = sim.call("simulation_batch", spec).unwrap();
    for case in [&test, &batch["cases"][0]] {
        assert_eq!(case["capture"]["retained_boundaries"], 4);
        let graph = &case["failure"]["explanation"];
        assert_eq!(graph["resolved_target"]["component"]["id"], 3);
        assert_eq!(graph["history"]["target_transitions"][1]["after"], "0010");
    }
    assert_eq!(batch["cases"][1]["capture"]["watch"], json!([]));
    assert_eq!(sim.state(), before);
}

#[test]
fn w9_memory_limit_rolls_back_history_and_stable_progress() {
    let mut sim = super::open_project(COUNTER);
    sim.service = crate::Service::with_root(&sim.temp.0)
        .unwrap()
        .with_memory_limit_mib(1)
        .unwrap();
    sim.id = super::open(&mut sim.service, std::path::Path::new("test.lrs"));
    sim.call("simulation_open", json!({"capture":{"watch":[1]}}))
        .unwrap();
    sim.act("simulation_tick", json!({}));
    let before = sim.state();
    let error = sim
        .call(
            "simulation_run",
            json!({"ticks":256,"capture":{"window":256,"watch":vec![3;256]}}),
        )
        .unwrap_err();
    assert_eq!(error.code, "memory_limit");
    assert_eq!(error.details["category"], "runtimes");
    assert_eq!(sim.state(), before);
    sim.act("simulation_tick", json!({}));
    assert_eq!(sim.state()["capture"]["watch"][0]["component"], 1);
}

#[test]
fn c1_total_change_limit_is_independent_of_retained_boundaries() {
    // Twenty contacts enter contention on odd ticks and clear on even ones.
    let mut project = Project::default();
    let root = &mut project.main_circuit_mut().circuit;
    root.add_component(component(Kind::Clock, 0, 0));
    for i in 1..20 {
        root.add_component(component(
            if i == 19 { Kind::Ground } else { Kind::Led },
            i * 100,
            0,
        ));
        root.add_wire(Point::new((i - 1) * 100, 0), Point::new(i * 100, 0));
    }
    let mut sim = session(&native(project));
    let run = sim
        .call(
            "simulation_run",
            json!({"ticks":210,"capture":{"window":256,"abnormal_changes":true,"watch":[1]}}),
        )
        .unwrap();
    let capture = &run["capture"];
    assert_eq!(capture["truncated"], true);
    assert_eq!(capture["retained_boundaries"], 211);
    assert_eq!(capture["mode"], "incremental");
    assert_eq!(capture["total_ports"], 20);
    assert_eq!(capture["scanned_ports"], 20);
    assert_eq!(capture["scope_instances"], 1);
    assert_eq!(capture["scan_truncated"], false);
    assert_eq!(capture["window_evicted"], false);
    assert_eq!(capture["total_abnormal_changes"], 4200);
    assert_eq!(capture["changes_dropped"], 3944);
    let changes = capture["abnormal_changes"].as_array().unwrap();
    assert_eq!(changes.len(), 256);
    assert_eq!(changes.first().unwrap()["tick"], 198);
    assert_eq!(changes.last().unwrap()["tick"], 210);
    let graph = sim
        .call("simulation_explain", json!({"target":1,"history":"recent"}))
        .unwrap();
    assert_eq!(
        graph["history"]["target_transitions"]
            .as_array()
            .unwrap()
            .len(),
        210
    );
}

#[test]
fn w9_reading_recent_evidence_keeps_the_live_cursor_valid() {
    let mut sim = session(&memory_project());
    let config = json!({"abnormal_changes":true,"scope":"subtree"});
    let query = json!({"issues":["x"],"scope":"subtree","limit":1});
    let first = sim
        .call("simulation_open", json!({"capture":config,"observe":query}))
        .unwrap();
    let cursor = first["observation"]["next_cursor"].as_str().unwrap();
    let graph = sim
        .call(
            "simulation_explain",
            json!({"target":"Left/Code","history":"recent"}),
        )
        .unwrap();
    let page = sim
        .call(
            "simulation_state",
            json!({"observe":{"issues":["x"],"scope":"subtree","limit":1,"cursor":cursor}}),
        )
        .unwrap();
    assert_eq!(page["capture"], first["capture"]);
    assert_eq!(graph["tick"], page["ticks"]);
    assert_eq!(graph["step"], page["steps"]);
}

#[test]
fn b3_summary_projects_the_same_bounded_traversal_and_recent_history() {
    let mut p = Project::default();
    let root = &mut p.main_circuit_mut().circuit;
    let mut pos = Point::new(400, 0);
    for _ in 0..12 {
        let mut gate = component(Kind::Gate(Gate::Not), pos.x, pos.y);
        gate.bits = 8;
        pos = gate.ports()[1];
        root.add_component(gate);
    }
    let mut sim = session(&native(p));
    sim.call(
        "simulation_open",
        json!({"capture":{"watch":[1],"abnormal_changes":true}}),
    )
    .unwrap();
    let before = sim.state();
    let mut options = json!({"target":1,"max_depth":32,"max_nodes":512,"history":"recent"});
    let full = sim.call("simulation_explain", options.clone()).unwrap();
    options["detail"] = "full".into();
    assert_eq!(
        sim.call("simulation_explain", options.clone()).unwrap(),
        full
    );
    options["detail"] = "summary".into();
    let short = sim.call("simulation_explain", options.clone()).unwrap();
    assert_eq!(short["node_count"], full["nodes"].as_array().unwrap().len());
    assert_eq!(short["edge_count"], full["edges"].as_array().unwrap().len());
    assert!(short["node_count"].as_u64().unwrap() > 180);
    for key in ["nodes", "edges", "roots", "suggested_budget"] {
        assert!(short.get(key).is_none());
    }
    for key in [
        "resolved_target",
        "bits",
        "tick",
        "step",
        "pending",
        "pending_count",
        "settled",
        "max_depth",
        "max_nodes",
        "truncation",
        "history",
    ] {
        assert_eq!(short[key], full[key]);
    }
    assert_eq!(short["history"]["capture_enabled"], true);
    assert_eq!(short["truncated"], false);
    let expanded = sim
        .call(
            "simulation_explain",
            json!({"target":1,"expand_budget":true}),
        )
        .unwrap();
    assert!(expanded["budget_attempts"].as_u64().unwrap() > 1);
    assert_eq!(expanded["truncated"], false);
    assert_eq!(expanded["nodes"], full["nodes"]);
    assert_eq!(short["boundaries"].as_array().unwrap().len(), 1);
    let stop = &short["boundaries"][0];
    assert_eq!(stop["stop"], "floating_input");
    assert_eq!(stop["bits"], json!([0, 1, 2, 3, 4, 5, 6, 7]));
    assert_eq!(stop["resolved_values"], json!(vec!["X"; 8]));
    assert_eq!(short["findings"].as_array().unwrap().len(), 8);
    for bit in 0..8 {
        assert_eq!(
            short["findings"][bit],
            json!({"path":[],"circuit":1,"component":12,"port":1,"bit":bit,"finding":"floating_input"})
        );
    }
    // Measure the projection independently of the unchanged abnormal-change history.
    options["history"] = "none".into();
    let compact = sim.call("simulation_explain", options.clone()).unwrap();
    options["detail"] = "full".into();
    let verbose = sim.call("simulation_explain", options.clone()).unwrap();
    assert!(compact.to_string().len() * 10 < verbose.to_string().len());
    options["detail"] = "summary".into();
    for (depth, limit, stop, next) in [
        (0, 128, "max_depth", [1, 256]),
        (20, 300, "max_depth", [32, 512]),
        (32, 3, "max_nodes", [32, 6]),
    ] {
        options["max_depth"] = depth.into();
        options["max_nodes"] = limit.into();
        let limited = sim.call("simulation_explain", options.clone()).unwrap();
        assert_eq!(limited["truncated"], true);
        assert_eq!(limited["boundaries"][0]["stop"], stop);
        assert_eq!(
            limited["suggested_budget"],
            json!({"max_depth":next[0],"max_nodes":next[1]})
        );
    }
    for detail in [json!("short"), json!(null), json!(false)] {
        options["detail"] = detail;
        assert_eq!(
            sim.call("simulation_explain", options.clone())
                .unwrap_err()
                .code,
            "invalid_arguments"
        );
    }
    assert_eq!(sim.state(), before);
}

#[test]
fn b3_summary_on_failure_keeps_storage_evidence_and_history() {
    let mut sim = session(COUNTER);
    let spec = json!({"steps":[{"run":{"ticks":3}},{"assert":{"target":3,"op":"eq","value":0}}],
        "capture":{"watch":[3]},"explain_on_failure":{"history":"recent","detail":"summary"}});
    let test = sim.call("simulation_test", spec).unwrap();
    let graph = &test["failure"]["explanation"];
    assert_eq!(graph["boundaries"][0]["stop"], "storage");
    assert_eq!(graph["history"]["target_transitions"][1]["after"], "0010");
    assert!(graph.get("nodes").is_none());
}

#[test]
fn c1_explanation_grows_exhausted_budgets_only_up_to_explicit_caps() {
    let mut p = Project::default();
    let root = &mut p.main_circuit_mut().circuit;
    let mut pos = Point::new(400, 0);
    for _ in 0..5 {
        let mut gate = component(Kind::Gate(Gate::Not), pos.x, pos.y);
        gate.bits = 16;
        pos = gate.ports()[1];
        root.add_component(gate);
    }
    let mut sim = session(&native(p));
    let initial = sim.state();
    let mut opts = json!({"target":1,"detail":"summary"});
    let limited = sim.call("simulation_explain", opts.clone()).unwrap();
    assert_eq!(limited["truncation"], json!(["max_nodes"]));
    assert_eq!(limited["node_count"], 128);
    assert!(limited.get("budget_attempts").is_none());
    opts["expand_budget"] = true.into();
    let expanded = sim.call("simulation_explain", opts.clone()).unwrap();
    assert_eq!(expanded["budget_attempts"], 2);
    assert_eq!(expanded["max_depth"], 12);
    assert_eq!(expanded["max_nodes"], 256);
    assert_eq!(expanded["truncated"], false);
    assert!(expanded["node_count"].as_u64().unwrap() > 128);
    opts["max_nodes"] = 140.into();
    let capped = sim.call("simulation_explain", opts.clone()).unwrap();
    assert_eq!(capped["budget_attempts"], 2);
    assert_eq!(capped["node_count"], 140);
    assert_eq!(capped["truncated"], true);
    opts["max_depth"] = 0.into();
    let capped = sim.call("simulation_explain", opts.clone()).unwrap();
    assert_eq!(capped["budget_attempts"], 1);
    assert_eq!(capped["truncation"], json!(["max_depth"]));
    opts["expand_budget"] = Value::Null;
    assert_eq!(
        sim.call("simulation_explain", opts).unwrap_err().code,
        "invalid_arguments"
    );
    assert_eq!(sim.state(), initial);
}
