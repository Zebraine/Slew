use super::{
    BIN, Client,
    action_project::register_file,
    memory_project::{memory_project, native},
};
use serde_json::{Value, json};
use slew_core::{Component, Kind, MemoryInterface, Point, Project};
use std::{fs, path::PathBuf, process::Command};

struct Files(PathBuf);
impl Files {
    fn new(bytes: Vec<u8>) -> Self {
        let path = std::env::temp_dir().join(format!("batch-{:016x}", getrandom::u64().unwrap()));
        fs::create_dir(&path).unwrap();
        fs::write(path.join("test.lrs"), bytes).unwrap();
        Self(path)
    }
    fn root(&self) -> &str {
        self.0.to_str().unwrap()
    }
}
impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn ram_project(mut p: Project) -> Vec<u8> {
    let c = &mut p.main_circuit_mut().circuit;
    let mut ram = Component::new(Kind::Ram, Point::new(900, 200));
    ram.label = "Data".into();
    ram.memory.address_bits = 16;
    ram.memory.interface = MemoryInterface::Separate;
    c.add_component(ram);
    let mut clock = Component::new(Kind::Clock, Point::new(800, 500));
    clock.label = "Clock".into();
    c.add_component(clock);
    native(p)
}

#[test]
fn fresh_and_checkpoint_cases_share_code_but_isolate_wasm_ram_and_vcd() {
    let (_modules, project) = register_file();
    let files = Files::new(ram_project(project));
    fs::write(files.0.join("test.hex"), "v2.0 raw\na5 01\n").unwrap();
    let mut client = Client::start(&["--root", files.root(), "serve", "--jobs", "4"]);
    let mut call = |name: &str, args: Value| client.data(name, args);
    let id = call("project_open", json!({"path":"test.lrs"}))["session_id"].clone();
    let args = json!({"session":id});
    let opened = call("simulation_open", args.clone());
    assert_eq!(opened["plugins"][0]["status"], "loaded");
    call(
        "simulation_plugin_action",
        json!({"session":id,"id":1,"action":"write","argument":"1 ABC"}),
    );
    call(
        "simulation_memory_write",
        json!({"session":id,"label":"Data","words":[77]}),
    );
    let checkpoint = call("simulation_checkpoint", args.clone())["checkpoint_id"].clone();
    let baseline = call("simulation_state", args.clone());
    for fork in [false, true] {
        let cases: Vec<_> = (0..8)
            .map(|i| {
                let setup = if fork {
                    json!([])
                } else {
                    json!([{"ram":"Data","hex_path":"test.hex"}])
                };
                let mut case = json!({"name":format!("case-{i}"),"setup":setup,"steps":[
                {"assert_memory":{"target":"Data","words":[if fork{77}else{165}]}},
                {"assert":{"target":3,"op":"eq","value":if fork {0xabc}else{0}}},
                {"plugin_action":{"target":1,"action":"write","argument":format!("1 {:X}",i+1)}},
                {"tick":{"count":8-i}},
                {"assert":{"target":3,"op":"eq","value":i+1}}]});
                if i == 0 {
                    case["vcd"] = json!({"path":"trace.vcd"});
                }
                case
            })
            .collect();
        let mut spec = json!({"session":id,"jobs":1,"watch":["Clock",3],"cases":cases});
        if fork {
            spec["checkpoint"] = checkpoint.clone();
        }
        let one = call("simulation_batch", spec.clone());
        assert_eq!(one["passed_count"], 8, "{one}");
        let wave = files.0.join("trace.vcd");
        let bytes = fs::read(&wave).unwrap();
        fs::remove_file(&wave).unwrap();
        spec["jobs"] = 4.into();
        let four = call("simulation_batch", spec);
        assert_eq!(four["jobs"], 4);
        assert_eq!(one["cases"].to_string(), four["cases"].to_string());
        assert_eq!(bytes, fs::read(&wave).unwrap());
        fs::remove_file(wave).unwrap();
        for i in 0..8 {
            assert_eq!(four["cases"][i]["name"], format!("case-{i}"));
            assert_eq!(four["cases"][i]["ticks"], 8 - i);
        }
        assert_eq!(call("simulation_state", args.clone()), baseline);
    }
    let reset = call(
        "simulation_batch",
        json!({"session":id,"cases":[{"checkpoint":checkpoint,"reset":true,"steps":[{"assert_memory":{"target":"Data","words":[0]}}]}]}),
    );
    assert_eq!(reset["passed"], true, "{reset}");
    client.finish();
}

#[test]
fn standalone_exit_codes_cli_overrides_and_preflight() {
    let files = Files::new(memory_project());
    let mut suite = json!({"jobs":1,"circuit":"Bank","watch":["Clk"],"cases":vec![json!({"steps":[{"assert_memory":{"target":"Data","words":[0]}}]});4]});
    let run = |suite: &Value, passed: bool| {
        let mut input = suite.clone();
        input["protocol"] = 2.into();
        input["path"] = "test.lrs".into();
        fs::write(files.0.join("suite.json"), input.to_string()).unwrap();
        let result = Command::new(BIN)
            .args([
                "--root",
                files.root(),
                "sim",
                "test",
                "suite.json",
                "--jobs",
                "4",
            ])
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(v["data"]["passed"], passed, "{v}");
        assert_eq!(v["data"]["jobs"], 4);
        assert_eq!(result.status.success(), passed);
    };
    run(&suite, true);
    suite["cases"][0]["steps"][0]["assert_memory"]["words"] = json!([1]);
    run(&suite, false);
    suite["protocol"] = 2.into();
    suite["path"] = "test.lrs".into();
    fs::write(files.0.join("batch.json"), suite.to_string()).unwrap();
    let result = Command::new(BIN)
        .args([
            "--root",
            files.root(),
            "sim",
            "test",
            "batch.json",
            "--jobs",
            "1",
            "--fail-fast",
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["data"]["failed_count"], 1, "{report}");
    assert_eq!(report["data"]["skipped_count"], 3);
    let mut client = Client::start(&["--root", files.root(), "serve"]);
    let id = client.data("project_open", json!({"path":"test.lrs"}))["session_id"].clone();
    for jobs in [0, 65] {
        client.send(json!({"tool":"simulation_batch","arguments":{"session":id,"jobs":jobs,"cases":[{"steps":[{"tick":{}}]}]}}));
        assert_eq!(client.read()["error"]["code"], "invalid_arguments");
    }
    let wave = json!({"steps":[{"tick":{}}],"vcd":{"output":"trace.vcd"}});
    for (case, code) in [
        (
            json!({"steps":[{"tick":{}}],"vcd":{"path":"./trace.vcd"}}),
            "invalid_arguments",
        ),
        (json!({"steps":[]}), "invalid_arguments"),
        (
            json!({"steps":[{"reset":{}}],"checkpoint":"absent"}),
            "invalid_checkpoint",
        ),
        (
            json!({"steps":[{"memory_write":{"target":"Left/Data","hex_path":"../outside.hex"}}]}),
            "path_outside_root",
        ),
        (
            json!({"steps":[{"settle":{}}],"memory_limit_mib":2}),
            "invalid_arguments",
        ),
    ] {
        client.send(json!({"tool":"simulation_batch","arguments":{"session":id,"watch":["Left/Clk"],"cases":[wave,case]}}));
        let response = client.read();
        assert_eq!(response["error"]["code"], code, "{response}");
        assert!(!files.0.join("trace.vcd").exists());
    }
    client.finish();
}

#[test]
fn w8_low_limit_rejects_growth_and_preserves_the_parent() {
    let files = Files::new(ram_project(Project::default()));
    for (name, n) in [("small", 7000), ("large", 20000)] {
        fs::write(
            files.0.join(format!("{name}.hex")),
            format!("v2.0 raw\n{}", "1 0 ".repeat(n)),
        )
        .unwrap();
    }
    let mut c = Client::start(&["--memory-limit-mib", "1", "--root", files.root(), "serve"]);
    c.send(json!({"tool":"project_open","arguments":{"path":"test.lrs"}}));
    let id = c.read()["data"]["session_id"].clone();
    let mut call = |tool: &str, mut args: Value| {
        args["session"] = id.clone();
        c.send(json!({"tool":tool,"arguments":args}));
        c.read()
    };
    let check = |e: &Value, category: &str| {
        assert_eq!(e["code"], "memory_limit", "{e}");
        let d = &e["details"];
        assert_eq!(d["category"], category);
        assert_eq!(d["limit_bytes"], 1048576);
        assert_eq!(d["breakdown"].as_object().unwrap().len(), 5);
        assert!(
            d["used_bytes"].as_u64().unwrap() + d["requested_bytes"].as_u64().unwrap() > 1048576
        );
    };
    assert_eq!(call("simulation_open", json!({}))["ok"], true);
    let many = call(
        "simulation_batch",
        json!({"jobs":4,"cases":vec![json!({"steps":[{"tick":{}}]});256]}),
    );
    assert_eq!(
        many["data"]["passed_count"], 256,
        "{}",
        many["data"]["error_count"]
    );
    assert_eq!(
        call(
            "simulation_memory_write",
            json!({"label":"Data","hex_path":"small.hex"})
        )["ok"],
        true
    );
    let query = json!({"observe":{"issues":["x"],"limit":1}});
    let before = call("simulation_state", query.clone());
    let cursor = before["data"]["observation"]["next_cursor"]
        .as_str()
        .unwrap();
    let saved = call("simulation_checkpoint", json!({}))["data"]["checkpoint_id"].clone();
    assert!(saved.is_string());
    let branch = json!({"checkpoint":saved});
    check(
        &call("simulation_checkpoint", json!({}))["error"],
        "checkpoints",
    );
    check(
        &call("simulation_fork", branch.clone())["error"],
        "runtimes",
    );
    check(
        &call(
            "simulation_memory_write",
            json!({"label":"Data","hex_path":"large.hex"}),
        )["error"],
        "runtimes",
    );
    let report = call(
        "simulation_batch",
        json!({"jobs":1,"checkpoint":saved,"fail_fast":true,"cases":vec![json!({"steps":[{"tick":{}}]});2]}),
    );
    assert_eq!(report["data"]["error_count"], 1, "{report}");
    assert_eq!(report["data"]["skipped_count"], 1);
    check(&report["data"]["cases"][0]["error"], "batch");
    let failed = call(
        "simulation_run",
        json!({"ticks":20000,"watch":["Clock"],"vcd":{"output":"failed.vcd"}}),
    );
    check(&failed["error"], "vcd");
    assert_eq!(call("simulation_state", query), before);
    assert_eq!(
        call(
            "simulation_state",
            json!({"observe":{"issues":["x"],"cursor":cursor}})
        )["ok"],
        true
    );
    assert!(!files.0.join("failed.vcd").exists());
    assert_eq!(call("simulation_state", json!({}))["data"]["ticks"], 0);
    assert_eq!(
        call("simulation_memory_read", json!({"label":"Data","count":2}))["data"]["words"],
        json!([1, 0])
    );
    assert_eq!(call("simulation_restore", branch)["ok"], true);
    assert_eq!(
        call(
            "simulation_memory_write",
            json!({"label":"Data","clear":true})
        )["ok"],
        true
    );
    assert_eq!(
        call("simulation_fork", json!({"checkpoint":saved}))["ok"],
        true
    );
    c.finish();
}

#[test]
fn serial_and_parallel_servers_share_one_budget_across_session_workers() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for jobs in ["1", "4"] {
        let mut client = Client::start(&["--memory-limit-mib", "1", "serve", "--jobs", jobs]);
        let mut call = |tool: &str, args: Value| client.tool(tool, args);
        let huge = call(
            "project_open",
            json!({"path":base.join("course/pipeline-interrupt.lrs")}),
        );
        assert_eq!(huge["error"]["code"], "memory_limit");
        assert_eq!(huge["error"]["details"]["category"], "cache");
        let (modules, project) = register_file();
        let path = modules.write("register-file.lrs", &native(project));
        let first = call("project_open", json!({"path":path}))["data"]["session_id"].clone();
        let second = call("project_open", json!({"path":path}))["data"]["session_id"].clone();
        let a = json!({"session":first});
        let b = json!({"session":second});
        let opened = call("simulation_open", a.clone());
        assert_eq!(opened["ok"], true, "{opened}");
        let rejected = call("simulation_open", b.clone());
        assert_eq!(rejected["error"]["code"], "memory_limit", "{rejected}");
        assert_eq!(rejected["error"]["details"]["category"], "runtimes");
        assert_eq!(call("simulation_state", a.clone())["data"]["ticks"], 0);
        assert_eq!(call("project_close", a)["data"]["closed"], true);
        assert_eq!(call("simulation_open", b)["ok"], true);
        client.finish();
    }
}

#[test]
fn c1_capture_modes_match_wasm_output_contention_and_clearance() {
    let (_modules, mut project) = register_file();
    let root = &mut project.main_circuit_mut().circuit;
    let mut low = Component::new(Kind::Ground, root.component(1).unwrap().ports()[0]);
    low.bits = 32;
    root.add_component(low);
    let files = Files::new(native(project));
    let mut client = Client::start(&["--root", files.root(), "serve"]);
    let session = client.data("project_open", json!({"path":"test.lrs"}))["session_id"].clone();
    let write =
        |argument| json!({"plugin_action":{"target":1,"action":"write","argument":argument}});
    let case = |mode| {
        json!({"capture":{"abnormal_changes":true,"mode":mode,"window":1},
        "steps":[write("1 1"),write("1 2"),write("1 0")]})
    };
    let result = client.data(
        "simulation_batch",
        json!({"session":session,"cases":[case("incremental"),case("full_scan")]}),
    );
    client.finish();
    let evidence = |index: usize| {
        let capture = &result["cases"][index]["capture"];
        let mut entries = capture["abnormal_changes"].as_array().unwrap().clone();
        for entry in &mut entries {
            entry.as_object_mut().unwrap().remove("generation");
        }
        let output: Vec<_> = entries
            .iter()
            .filter(|e| e["component"] == 1 && e["port"] == 0 && !e["before"].is_null())
            .collect();
        assert_eq!(output.len(), 3);
        assert_eq!(output[0]["kind"], "entered");
        assert_eq!(output[1]["kind"], "changed");
        assert_eq!(output[2]["kind"], "cleared");
        assert_eq!(output[2]["after"], "0".repeat(32));
        entries
    };
    assert_eq!(evidence(0), evidence(1));
}

#[test]
fn c1_target_kind_narrows_input_and_label_misses_suggest_descendants() {
    let mut project = Project::default();
    let child = project.add("Interrupt".into()).unwrap();
    let mut pin = Component::new(Kind::Pin, Point::ZERO);
    pin.label = "Trap".into();
    project
        .circuit_mut(child)
        .unwrap()
        .circuit
        .add_component(pin);
    let mut instance = project.instance(child, Point::new(500, 0)).unwrap();
    instance.label = "IRQ".into();
    let circuit = &mut project.main_circuit_mut().circuit;
    circuit.add_component(instance);
    for (x, kind) in [(0, Kind::Pin), (100, Kind::Tunnel)] {
        let mut part = Component::new(kind, Point::new(x, 0));
        part.label = "Trip".into();
        circuit.add_component(part);
    }
    let files = Files::new(native(project));
    let mut client = Client::start(&["--root", files.root(), "serve"]);
    let session = client.data("project_open", json!({"path":"test.lrs"}))["session_id"].clone();
    client.data("simulation_open", json!({"session":session}));
    let ambiguous = client.tool(
        "simulation_set_input",
        json!({"session":session,"label":"Trip","value":1}),
    );
    assert_eq!(ambiguous["error"]["code"], "ambiguous_target");
    let target = json!({"label":"Trip","kind":"Pin"});
    client.data(
        "simulation_set_input",
        json!({"session":session,"label":"Trip","kind":"Pin","value":1}),
    );
    let state = client.data(
        "simulation_state",
        json!({"session":session,"watch":[target]}),
    );
    assert_eq!(state["watch"][0]["number"], 1);
    let batch = client.data("simulation_batch",json!({"session":session,"cases":[{"steps":[
        {"set_input":{"target":target,"value":1}},{"assert":{"target":target,"op":"eq","value":1}}
    ]}]}));
    assert_eq!(batch["cases"][0]["passed"], true, "{batch}");
    for (tool, args) in [
        (
            "simulation_state",
            json!({"session":session,"watch":["trap"]}),
        ),
        (
            "simulation_set_input",
            json!({"session":session,"label":"trap","value":1}),
        ),
        (
            "simulation_explain",
            json!({"session":session,"target":"trap"}),
        ),
    ] {
        let reply = client.tool(tool, args);
        let error = &reply["error"];
        assert_eq!(error["code"], "invalid_target");
        let details = &error["details"];
        assert_eq!(details["circuit"], state["root"]["id"]);
        assert_eq!(details["target"]["label"], "trap");
        assert_eq!(
            details["suggestions"][0],
            json!({"path":["IRQ"],"label":"Trap","kind":"Pin","target":"IRQ/Trap"})
        );
        assert_eq!(details["suggestions"][1]["target"], "Trip");
    }
    client.data(
        "simulation_state",
        json!({"session":session,"watch":["IRQ/Trap"]}),
    );
    client.finish();
}
