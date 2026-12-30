use super::{COUNTER, component, memory_project, native, session};
use crate::memory::{Category, DEFAULT_LIMIT};
use crate::tests::simulation_control::action_project::register_file;
use serde_json::json;
use slew_core::{Gate, Kind, Point, Project};

#[test]
fn a6_quiet_ticks_preserve_sparse_events_and_explanation_evidence() {
    let mut project = Project::default();
    let root = &mut project.main_circuit_mut().circuit;
    let mut clock = component(Kind::Clock, 0, 0);
    clock.label = "Slow".into();
    clock.sequential.low_ticks = 100;
    clock.sequential.high_ticks = 200;
    root.add_component(clock);
    let mut probe = component(Kind::Probe, 0, 0);
    probe.label = "Q".into();
    root.add_component(probe);
    let mut sim = session(&native(project));
    let run = sim
        .call(
            "simulation_run",
            json!({
                "ticks":550, "watch":[2], "sample_every":1,
                "capture":{"watch":[2,1],"window":2,"edge_summary":true,"include_table":true}
            }),
        )
        .unwrap();
    let capture = &run["capture"];
    let edges = &capture["edge_summary"];
    assert_eq!(run["trace"].as_array().unwrap().len(), 550);
    assert_eq!(capture["boundaries"][0]["tick"], 549);
    assert_eq!(capture["truncated"], true);
    assert_eq!(edges["initial_stamp"]["tick"], 0);
    assert_eq!(edges["initial_stamp"]["relative_tick"], 0);
    assert_eq!(edges["boundaries_observed"], 551);
    assert_eq!(edges["total_edges"], 6);
    assert_eq!(edges["retained_edges"], 6);
    assert_eq!(edges["max_edges"], 512);
    assert_eq!(edges["dropped_edges"], 0);
    assert_eq!(edges["truncated"], false);
    assert_eq!(
        edges["signals"][0],
        json!({
            "index":0,"path":[],"circuit":1,"component":2,"port":0,"label":"Q",
            "port_name":"in","display_name":"Q","bits":1,"initial":"0","final":"1","transitions":3
        })
    );
    assert_eq!(edges["events"].as_array().unwrap().len(), 3);
    assert_eq!(
        edges["table"],
        "@0 init Q=0 Slow=0\n@100 Q:0->1 Slow:0->1\n@300 Q:1->0 Slow:1->0\n@400 Q:0->1 Slow:0->1"
    );
    let graph = sim
        .call("simulation_explain", json!({"target":2,"history":"recent"}))
        .unwrap();
    for (i, tick) in [100, 300, 400].into_iter().enumerate() {
        let event = &edges["events"][i];
        assert_eq!(event["tick"], tick);
        assert_eq!(event["relative_tick"], tick);
        assert_eq!(event["pending"], false);
        assert_eq!(event["settled"], true);
        for (signal, field) in ["target_transitions", "related_transitions"]
            .into_iter()
            .enumerate()
        {
            let transitions = graph["history"][field].as_array().unwrap();
            assert_eq!(transitions.len(), 3);
            let transition = &transitions[i];
            assert_eq!(
                transition["component"],
                edges["signals"][signal]["component"]
            );
            for key in ["tick", "step", "generation", "relative_tick"] {
                assert_eq!(transition[key], event[key]);
            }
            assert_eq!(
                event["changes"][signal],
                json!({
                    "signal":signal,"before":transition["before"],"after":transition["after"]
                })
            );
            assert!(!transition["node_ids"].as_array().unwrap().is_empty());
        }
    }
    assert_eq!(sim.state()["capture"], *capture);
}

#[test]
fn a6_watch_order_counts_and_whole_event_eviction_survive_overlap() {
    let mut sim = session(COUNTER);
    let run = sim
        .call(
            "simulation_run",
            json!({"ticks":5,"capture":{
                "watch":[3,{"id":2,"port":"q"},3],"edge_summary":true,"window":1,"max_edges":7,
                "include_table":true
            }}),
        )
        .unwrap();
    let edges = &run["capture"]["edge_summary"];
    assert_eq!(edges["total_edges"], 9);
    assert_eq!(edges["retained_edges"], 6);
    assert_eq!(edges["dropped_edges"], 3);
    assert_eq!(edges["truncated"], true);
    assert_eq!(edges["events"].as_array().unwrap().len(), 2);
    assert_eq!(edges["events"][0]["tick"], 3);
    assert_eq!(edges["events"][1]["tick"], 5);
    for signal in edges["signals"].as_array().unwrap() {
        assert_eq!(signal["transitions"], 3);
        assert_eq!(signal["final"], "0011");
    }
    assert_eq!(
        edges["table"],
        "@0 init #0=0x0 Count.q=0x0 #2=0x0\n@3 #0:0x1->0x2 Count.q:0x1->0x2 #2:0x1->0x2\n@5 #0:0x2->0x3 Count.q:0x2->0x3 #2:0x2->0x3\n# truncated: dropped 3 earlier edges"
    );
    let graph = sim
        .call("simulation_explain", json!({"target":3,"history":"recent"}))
        .unwrap();
    for field in ["target_transitions", "related_transitions"] {
        let transitions = graph["history"][field].as_array().unwrap();
        assert_eq!(transitions.len(), 2);
        assert_eq!(transitions[0]["tick"], 3);
        assert_eq!(transitions[1]["tick"], 5);
    }
    sim.act("simulation_reset", json!({}));
    let run = sim
        .call(
            "simulation_run",
            json!({"ticks":3,"capture":{
                "watch":[1,3,{"id":2,"port":"q"}],"edge_summary":true,"max_edges":2
            }}),
        )
        .unwrap();
    let edges = &run["capture"]["edge_summary"];
    assert_eq!(edges["events"].as_array().unwrap().len(), 1);
    assert_eq!(
        edges["events"][0]["changes"],
        json!([
            {"signal":0,"before":"0","after":"1"},
            {"signal":1,"before":"0001","after":"0010"}
        ])
    );
    assert_eq!(edges["total_edges"], 7);
    assert_eq!(edges["retained_edges"], 2);
    assert_eq!(edges["dropped_edges"], 5);
    assert_eq!(edges["truncated"], true);
    assert_eq!(edges["signals"][2]["transitions"], 2);
    assert_eq!(edges["signals"][2]["final"], "0010");
    assert!(edges.get("table").is_none());
}

#[test]
fn a6_history_spans_the_full_edge_limit_without_repeating_recent_frames() {
    let mut sim = session(COUNTER);
    let run = sim
        .call(
            "simulation_run",
            json!({
                "ticks":4100,"capture":{"watch":[1],"window":4,"edge_summary":true,"max_edges":4096}
            }),
        )
        .unwrap();
    let edges = &run["capture"]["edge_summary"];
    assert_eq!(edges["retained_edges"], 4096);
    assert_eq!(edges["dropped_edges"], 4);
    assert_eq!(edges["signals"][0]["transitions"], 4100);
    let graph = sim
        .call("simulation_explain", json!({"target":1,"history":"recent"}))
        .unwrap();
    let transitions = graph["history"]["target_transitions"].as_array().unwrap();
    assert_eq!(transitions.len(), 4096);
    for (index, change) in transitions.iter().enumerate() {
        assert_eq!(change["tick"], index + 5);
    }
}

#[test]
fn a6_four_state_table_and_abnormal_evidence_share_pending_boundaries() {
    let mut project = Project::default();
    let root = &mut project.main_circuit_mut().circuit;
    for (label, x) in [("A", 0), ("B", 100), ("Bus", 200)] {
        let mut pin = component(Kind::Pin, x, 0);
        pin.bits = 4;
        pin.label = label.into();
        pin.pin.three_state = true;
        root.add_component(pin);
    }
    root.add_wire(Point::ZERO, Point::new(100, 0));
    let mut sim = session(&native(project));
    for id in 1..=3 {
        sim.act("simulation_set_input", json!({"id":id,"value":0}));
    }
    sim.call(
        "simulation_open",
        json!({"capture":{
            "watch":["Bus","A"],"abnormal_changes":true,"edge_summary":true,"include_table":true
        }}),
    )
    .unwrap();
    sim.act("simulation_set_enabled", json!({"enabled":false}));
    sim.act("simulation_set_input", json!({"id":3,"unknown":true}));
    sim.act("simulation_step", json!({}));
    sim.act("simulation_set_input", json!({"id":3,"value":10}));
    sim.act("simulation_settle", json!({}));
    sim.act("simulation_set_enabled", json!({"enabled":true}));
    sim.act("simulation_set_input", json!({"id":1,"value":5}));
    let state = sim.state();
    let edges = &state["capture"]["edge_summary"];
    assert_eq!(edges["boundaries_observed"], 6, "{edges}");
    assert_eq!(
        edges["table"],
        "@0 init Bus=0x0 A=0x0\n@0 Bus:0x0->XXXX\n@0 Bus:XXXX->0xA\n@0 A:0x0->0E0E"
    );
    assert_eq!(edges["signals"][1]["final"], "0E0E");
    let graph = sim
        .call("simulation_explain", json!({"target":1,"history":"recent"}))
        .unwrap();
    let transitions = graph["history"]["target_transitions"].as_array().unwrap();
    assert_eq!(transitions.len(), 1);
    assert_eq!(transitions[0]["issue"], "e");
    assert_eq!(transitions[0]["change_kind"], "entered");
}

#[test]
fn a6_deadline_checkpoint_fork_restore_and_reset_keep_independent_baselines() {
    let mut sim = session(&memory_project());
    let open = sim
        .call(
            "simulation_open",
            json!({"capture":{
                "watch":["Left/Output","Right/Output"],"edge_summary":true,
                "max_edges":8,"include_table":true,"window":1
            }}),
        )
        .unwrap();
    let initial = &open["capture"]["edge_summary"];
    assert_eq!(initial["boundaries_observed"], 1);
    assert_eq!(initial["signals"][0]["path"], json!([1]));
    assert_eq!(initial["signals"][1]["path"], json!([2]));
    sim.call(
        "simulation_memory_write",
        json!({"label":"Data","path":["Left"],"words":[171]}),
    )
    .unwrap();
    let failure = sim
        .call(
            "simulation_run",
            json!({"ticks":24,"until":{"target":"Left/Clk","op":"has_x"}}),
        )
        .unwrap_err();
    assert_eq!(failure.code, "deadline_expired");
    let saved = &failure.details["capture"]["edge_summary"];
    assert_eq!(saved["boundaries_observed"], 26);
    assert_eq!(saved["table"], "@0 init #0=0x0 #1=0x0\n@0 #0:0x0->0xAB");
    assert_eq!(sim.state()["capture"]["edge_summary"], *saved);
    let checkpoint = sim.call("simulation_checkpoint", json!({})).unwrap();
    let seed = json!({"checkpoint":checkpoint["checkpoint_id"]});
    let fork = sim.call("simulation_fork", seed.clone()).unwrap();
    let parent = std::mem::replace(&mut sim.id, fork["session_id"].as_str().unwrap().into());
    assert_eq!(sim.state()["capture"]["edge_summary"], *saved);
    sim.call(
        "simulation_memory_write",
        json!({"label":"Data","path":["Right"],"words":[13]}),
    )
    .unwrap();
    assert_eq!(sim.state()["capture"]["edge_summary"]["total_edges"], 2);
    sim.id = parent;
    assert_eq!(sim.state()["capture"]["edge_summary"], *saved);
    let result = sim.act("simulation_reset", json!({}));
    let reset = &result["state"]["capture"]["edge_summary"];
    assert_eq!(reset["events"], json!([]));
    assert_eq!(reset["total_edges"], 0);
    assert_eq!(reset["max_edges"], 8);
    assert_eq!(reset["boundaries_observed"], 1);
    assert_eq!(reset["initial_stamp"]["step"], 0);
    assert_eq!(reset["initial_stamp"]["tick"], 0);
    assert_ne!(
        reset["initial_stamp"]["generation"],
        initial["initial_stamp"]["generation"]
    );
    assert_eq!(reset["table"], initial["table"]);
    sim.call("simulation_restore", seed).unwrap();
    assert_eq!(sim.state()["capture"]["edge_summary"], *saved);
    sim.act("simulation_tick", json!({}));
    assert_eq!(
        sim.state()["capture"]["edge_summary"]["boundaries_observed"],
        27
    );
}

#[test]
fn a6_memory_denial_restores_prior_events_counts_and_lease() {
    let mut sim = session(COUNTER);
    sim.call(
        "simulation_run",
        json!({"ticks":3,"capture":{
            "watch":[1],"window":1,"edge_summary":true
        }}),
    )
    .unwrap();
    let before = sim.state();
    // Frames and the preceding value are already full. Leave room for
    // several ticks of edge growth, then force the live run to roll back.
    let memory = sim.service.cache.memory.clone();
    let used = || {
        memory
            .try_reserve(DEFAULT_LIMIT, Category::Batch)
            .err()
            .unwrap()
            .details["used_bytes"]
            .as_u64()
            .unwrap() as usize
    };
    let baseline = used();
    let pressure = memory
        .try_reserve(DEFAULT_LIMIT - baseline - 4096, Category::Batch)
        .unwrap();
    let error = sim
        .call("simulation_run", json!({"ticks":100}))
        .unwrap_err();
    assert_eq!(error.code, "memory_limit");
    assert_eq!(error.details["category"], "runtimes");
    assert!(error.details["used_bytes"].as_u64().unwrap() > (DEFAULT_LIMIT - 4096) as u64);
    assert_eq!(sim.state(), before);
    drop(pressure);
    assert_eq!(used(), baseline);
    let tick = sim.act("simulation_tick", json!({}));
    assert_eq!(tick["state"]["capture"]["edge_summary"]["total_edges"], 4);
}

#[test]
fn a6_isolated_tests_and_cases_return_edges_before_disposal() {
    let mut sim = session(COUNTER);
    let before = sim.state();
    let capture = json!({"window":1,"watch":[3],"edge_summary":true});
    let case = |expected| json!({"steps":[{"tick":{"count":4}},{"assert":{"target":3,"op":"eq","value":expected}}]});
    let batch = sim.call("simulation_batch",json!({
        "capture":capture,"explain_on_failure":{"history":"recent"},"cases":[case(2),case(0)]
    })).unwrap();
    for (index, expected) in [2, 0].into_iter().enumerate() {
        let mut spec = case(expected);
        spec["capture"] = capture.clone();
        spec["explain_on_failure"] = json!({"history":"recent"});
        let test = sim.call("simulation_test", spec).unwrap();
        for result in [&test, &batch["cases"][index]] {
            assert_eq!(result["passed"], index == 0);
            let edges = &result["capture"]["edge_summary"];
            assert_eq!(edges["total_edges"], 2);
            assert_eq!(edges["boundaries_observed"], 5);
            assert_eq!(edges["signals"][0]["final"], "0010");
            if index == 1 {
                let history = &result["failure"]["explanation"]["history"];
                assert_eq!(history["target_transitions"][0]["tick"], 1);
                assert_eq!(history["target_transitions"][1]["tick"], 3);
            }
        }
    }
    assert_eq!(sim.state(), before);
}

#[test]
fn a6_faulting_boundaries_are_reported_in_live_and_isolated_errors() {
    let (_modules, project) = register_file();
    let mut sim = session(&native(project));
    let capture = json!({"watch":[3],"edge_summary":true});
    sim.call("simulation_open", json!({"capture":capture}))
        .unwrap();
    sim.act(
        "simulation_plugin_action",
        json!({"id":1,"action":"write","argument":"1 FF"}),
    );
    let fault = sim
        .call(
            "simulation_plugin_action",
            json!({"id":1,"action":"write","argument":"0 FF"}),
        )
        .unwrap_err();
    assert_eq!(fault.code, "plugin_error");
    let edges = &fault.details["capture"]["edge_summary"];
    assert_eq!(edges["boundaries_observed"], 3);
    assert_eq!(
        edges["events"][0]["changes"][0]["after"],
        format!("{:032b}", 255)
    );
    assert_eq!(sim.state()["capture"]["edge_summary"], *edges);
    let steps = json!([{"plugin_action":{"target":1,"action":"write","argument":"0 FF"}}]);
    let test = sim
        .call("simulation_test", json!({"steps":steps,"capture":capture}))
        .unwrap_err();
    let batch = sim
        .call(
            "simulation_batch",
            json!({"cases":[{"steps":steps}],"capture":capture}),
        )
        .unwrap();
    for details in [&test.details, &batch["cases"][0]["error"]["details"]] {
        assert_eq!(details["fault"]["reason"], "plugin");
        assert_eq!(details["capture"]["edge_summary"]["boundaries_observed"], 2);
    }
    // The rising clock releases the feedback NAND and trips Stable's limit.
    let mut project = Project::default();
    let root = &mut project.main_circuit_mut().circuit;
    let gate = component(Kind::Gate(Gate::Nand), 200, 100);
    let ports = gate.ports();
    root.add_component(gate);
    root.add_component(slew_core::Component::new(Kind::Clock, ports[2]));
    root.add_route(ports[0], ports[1], false);
    let mut sim = session(&native(project));
    let run = sim
        .call(
            "simulation_run",
            json!({"ticks":10,"capture":{"watch":[2],"edge_summary":true}}),
        )
        .unwrap();
    let edges = &run["capture"]["edge_summary"];
    assert_eq!(run["stop_reason"], "propagation_limit");
    assert_eq!(edges["boundaries_observed"], 2);
    assert_eq!(edges["events"][0]["settled"], false);
    assert_eq!(edges["events"][0]["relative_tick"], 1);
    let stopped = sim.call("simulation_run", json!({"ticks":1})).unwrap_err();
    assert_eq!(stopped.details["capture"]["edge_summary"], *edges);
}

#[test]
fn a6_invalid_options_are_atomic_and_edge_fields_are_opt_in() {
    let mut sim = session(COUNTER);
    let initial = sim
        .call("simulation_open", json!({"capture":{"watch":[1]}}))
        .unwrap();
    let plain = &initial["capture"];
    assert_eq!(plain["mode"], "incremental");
    assert_eq!(plain["total_ports"], 0);
    assert!(plain.get("edge_summary").is_none());
    let disabled = sim
        .call(
            "simulation_open",
            json!({"capture":{"watch":[1],"edge_summary":false,"include_table":false}}),
        )
        .unwrap();
    assert_eq!(disabled["capture"], *plain);
    let before = sim.state();
    for config in [
        json!({"edge_summary":true}),
        json!({"watch":[],"abnormal_changes":true,"edge_summary":true}),
        json!({"watch":[1],"max_edges":1}),
        json!({"watch":[1],"edge_summary":false,"max_edges":512}),
        json!({"watch":[1],"include_table":true}),
        json!({"watch":[1],"edge_summary":false,"include_table":true}),
        json!({"watch":[1],"edge_summary":null}),
        json!({"watch":[1],"edge_summary":true,"max_edges":null}),
        json!({"watch":[1],"edge_summary":true,"include_table":null}),
        json!({"watch":[1],"edge_summary":true,"max_edges":0}),
        json!({"watch":[1],"edge_summary":true,"max_edges":4097}),
        json!({"watch":[1],"edge_summary":true,"max_edges":-1}),
        json!({"watch":[1],"edge_summary":true,"max_edges":1.5}),
        json!({"watch":[1],"edge_summary":1}),
        json!({"watch":[1],"edge_summary":true,"include_table":"yes"}),
        json!({"watch":[1],"edge_summary":true,"extra":0}),
    ] {
        for (tool, mut args) in [
            ("simulation_open", json!({})),
            ("simulation_run", json!({"ticks":1})),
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
    assert_eq!(sim.state(), before);
    let steps = json!([{"tick":{}}]);
    let test = sim
        .call(
            "simulation_test",
            json!({"steps":steps,"capture":{"watch":[1]}}),
        )
        .unwrap();
    let batch = sim
        .call(
            "simulation_batch",
            json!({"cases":[{"steps":steps}],"capture":{"watch":[1]}}),
        )
        .unwrap();
    let run = sim.call("simulation_run", json!({"ticks":1})).unwrap();
    for result in [&test, &batch["cases"][0], &run, &sim.state()] {
        assert!(result["capture"].get("edge_summary").is_none());
        assert_eq!(result["capture"]["total_abnormal_changes"], 0);
    }
}

#[test]
fn b3_edge_names_qualify_terminals_and_keep_aliases_local_to_capture() {
    let mut p = Project::default();
    let child = p.add("Control".into()).unwrap();
    for (y, label) in [(0, "MemWrite"), (50, "Halt")] {
        let mut pin = component(Kind::Pin, 0, y);
        pin.output = true;
        pin.label = label.into();
        p.circuit_mut(child).unwrap().circuit.add_component(pin);
    }
    let mut decode = p.instance(child, Point::new(300, 0)).unwrap();
    decode.label = "Decode".into();
    let root = &mut p.main_circuit_mut().circuit;
    root.add_component(decode);
    let mut ram = component(Kind::Ram, 600, 0);
    ram.label = "Data".into();
    ram.memory.interface = slew_core::MemoryInterface::Separate;
    root.add_component(ram);
    for (kind, label, x) in [(Kind::Clock, "Clock", 0), (Kind::Probe, "PC", 100)] {
        let mut part = component(kind, x, 0);
        part.label = label.into();
        root.add_component(part);
    }
    let mut sim = session(&native(p));
    let mut config = json!({"edge_summary":true,"include_table":true,"watch":[
        "Clock","PC",{"label":"Decode","port":"MemWrite"},
        {"label":"Data","port":"addr"},{"label":"Data","port":"in"}
    ]});
    let initial = sim
        .call("simulation_open", json!({"capture":config}))
        .unwrap();
    let summary = &initial["capture"]["edge_summary"];
    let names: Vec<_> = summary["signals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["display_name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["Clock", "PC", "Decode.MemWrite", "Data.addr", "Data.in"]
    );
    for name in names {
        assert!(
            summary["table"]
                .as_str()
                .unwrap()
                .contains(&format!(" {name}="))
        );
    }
    config["watch"][2]["alias"] = "cpu:store".into();
    let run = sim
        .call("simulation_run", json!({"ticks":2,"capture":config}))
        .unwrap();
    let summary = &run["capture"]["edge_summary"];
    assert_eq!(summary["signals"][2]["display_name"], "cpu:store");
    assert!(summary["table"].as_str().unwrap().contains(" cpu:store="));
    assert_eq!(
        sim.act("simulation_reset", json!({}))["state"]["capture"]["edge_summary"]["signals"][2]["display_name"],
        "cpu:store"
    );
    assert!(
        sim.call("simulation_state", json!({"watch":config["watch"]}))
            .is_err()
    );
    for alias in [
        json!(null),
        json!(123),
        json!(""),
        json!("bad name"),
        json!("#1"),
        json!("a".repeat(33)),
        json!("cpu:store"),
        json!("Clock"),
    ] {
        config["watch"][3]["alias"] = alias;
        assert_eq!(
            sim.call("simulation_open", json!({"capture":config}))
                .unwrap_err()
                .code,
            "invalid_arguments"
        );
    }
}
