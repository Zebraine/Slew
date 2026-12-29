use super::{Client, tool_error};
use serde_json::{Value, json};
use slew_core::{Arithmetic, Circuit, Component, Gate, Kind, Point, Project};

#[test]
fn w6_check_scope_is_strict_and_matches_the_shell() {
    let file =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cli/counter.lrs");
    let shell = super::command(&[
        "inspect",
        "check",
        file.to_str().unwrap(),
        "--scope",
        "hierarchy",
        "--detail",
        "all",
    ]);
    assert_eq!(shell["scope"], "hierarchy");
    let mut client = Client::start(&["serve"]);
    let id = client.data("project_open", json!({"path":file}))["session_id"].clone();
    for scope in [
        json!(null),
        json!("all"),
        json!("Hierarchy"),
        json!({"definition":null}),
        json!(0),
    ] {
        let err = tool_error(&client.tool("project_check", json!({"session":id,"scope":scope})));
        assert_eq!(err["code"], "invalid_arguments");
        assert_eq!(err["details"]["field_path"], "scope");
    }
    assert_eq!(
        client.data("project_check", json!({"session":id}))["scope"],
        "definition"
    );
    assert_eq!(
        client.data(
            "project_check",
            json!({"session":id,"scope":"hierarchy","detail":"all"})
        ),
        shell
    );
    client.finish();
}

fn pin(c: &mut Circuit, point: Point, label: &str, bits: u8, output: bool) {
    let mut p = Component::new(Kind::Pin, point);
    p.bits = bits;
    p.label = label.into();
    p.output = output;
    c.add_component(p);
}

// Change pin IDs and insertion order between the two implementations. The
// optional faulty mask clears just bit five, first visible on vector 33.
fn adder(c: &mut Circuit, reverse: bool, bug: bool) {
    let mut add = Component::new(Kind::Arithmetic(Arithmetic::Adder), Point::new(300, 300));
    add.bits = 8;
    let ports = add.ports();
    c.add_component(add);
    for i in if reverse { [2, 1] } else { [1, 2] } {
        pin(c, ports[i], if i == 1 { "A" } else { "B" }, 8, false);
    }
    if reverse {
        pin(c, ports[4], "Carry", 1, true);
    }
    let sum = if bug {
        let mut gate = Component::new(Kind::Gate(Gate::And), Point::new(500, 300));
        gate.bits = 8;
        let g = gate.ports();
        c.add_component(gate);
        let mut mask = Component::new(Kind::Constant, g[2]);
        mask.bits = 8;
        mask.constant = 0xdf;
        c.add_component(mask);
        let elbow = Point::new(400, 300);
        let bend = Point::new(400, g[1].y);
        c.add_wire(ports[0], elbow);
        c.add_wire(elbow, bend);
        c.add_wire(bend, g[1]);
        g[0]
    } else {
        ports[0]
    };
    pin(c, sum, "Sum", 8, true);
    if !reverse {
        pin(c, ports[4], "Carry", 1, true);
    }
}

fn fixture() -> Project {
    let mut p = Project::default();
    adder(&mut p.main_circuit_mut().circuit, false, false);
    for (name, bug) in [("Other", false), ("Bug", true)] {
        let id = p.add(name.into()).unwrap();
        adder(&mut p.circuit_mut(id).unwrap().circuit, true, bug);
    }
    for (name, invert) in [("Wire", false), ("Double", true)] {
        let id = p.add(name.into()).unwrap();
        let c = &mut p.circuit_mut(id).unwrap().circuit;
        let mut point = Point::new(200, 200);
        pin(c, point, "I", 1, false);
        if invert {
            for _ in 0..2 {
                let mut not = Component::new(Kind::Gate(Gate::Not), Point::ZERO);
                not.position = point - not.ports()[1];
                point = not.ports()[0];
                c.add_component(not);
            }
        }
        pin(c, point, "O", 1, true);
    }
    p
}

fn cli(c: &mut Client, request: Value) -> Value {
    c.send(request);
    let reply = c.read();
    assert_eq!(reply["ok"], true, "{reply}");
    reply["data"].clone()
}

#[test]
fn cli_sweeps_and_finds_the_first_bad_lane() {
    let path =
        std::env::temp_dir().join(format!("bitslice-{:016x}.lrs", getrandom::u64().unwrap()));
    std::fs::write(&path, super::memory_project::native(fixture())).unwrap();
    let mut c = Client::start(&["serve"]);
    let id = &cli(
        &mut c,
        json!({"tool":"project_open","arguments":{"path":path}}),
    )["session_id"];
    let file = path.to_str().unwrap();
    let proof = super::command(&[
        "sim",
        "equiv",
        file,
        "--circuit-b",
        "Other",
        "--four-state-corners",
        "false",
    ]);
    assert_eq!(proof["vector_counts"]["binary"], 65536);
    assert_eq!(proof["seed"], 1);
    assert_eq!(proof["pairings"]["inputs"][0]["b"], "A");
    assert_eq!(proof["counterexamples"], json!([]));
    let by_label = cli(
        &mut c,
        json!({"tool":"circuit_equivalence","arguments":{
            "session":id,"circuit_b":"Other","match":"labels","fixed_inputs":{"A":1,"B":0}
        }}),
    );
    assert_eq!(by_label["pairings"], proof["pairings"]);
    let abnormal = super::command(&[
        "sim",
        "truth-table",
        file,
        "--circuit",
        "Wire",
        "--vectors",
        r#"[{"I":0},{"I":"X"},{"I":"E"}]"#,
        "--rows",
        "abnormal",
        "--issues",
        r#"["x"]"#,
    ]);
    assert_eq!(abnormal["evaluated_vectors"], 3);
    assert_eq!(abnormal["rows"].as_array().unwrap().len(), 1);
    assert_eq!(abnormal["rows"][0]["inputs"]["I"], "X");
    let multi = super::command(&[
        "sim",
        "equiv",
        file,
        "--circuit-b",
        "Bug",
        "--seed",
        "89",
        "--match",
        "explicit",
        "--pin-map",
        r#"{"inputs":{"A":"B","B":"A"},"outputs":{"Carry":"Carry","Sum":"Sum"}}"#,
        "--max-counterexamples",
        "3",
    ]);
    assert_eq!(multi["pairings"]["inputs"][0]["b"], "B");
    assert_eq!(multi["seed"], 89);
    assert_eq!(multi["counterexamples"].as_array().unwrap().len(), 3);
    assert_eq!(multi["counterexamples"][2]["vector_index"], 34);
    assert_eq!(
        multi["counterexamples"][0]["differences"][0]["bit_indices"],
        json!([5])
    );
    assert_eq!(
        multi["counterexamples"][0]["inputs"],
        multi["counterexample"]["inputs"]
    );
    assert_eq!(multi["vector_counts"]["binary"], 35);
    assert_eq!(proof["proof"], "exhaustive", "{proof}");
    assert_eq!(proof["evaluated_vectors"], 65536);
    let bad = super::command(&["sim", "equiv", file, file, "--circuit-b", "Bug"]);
    assert_eq!(bad["equivalent"], false, "{bad}");
    assert_eq!(bad["proof"], "counterexample");
    assert_eq!(bad["evaluated_vectors"], 33);
    assert_eq!(bad["counterexample"]["inputs"], json!({"A":32,"B":0}));
    assert_eq!(bad["counterexample"]["outputs_a"]["Sum"]["number"], 32);
    assert_eq!(bad["counterexample"]["outputs_b"]["Sum"]["number"], 0);
    assert_eq!(bad["counterexample"]["differing_outputs"], json!(["Sum"]));
    let slice = super::command(&[
        "sim",
        "truth-table",
        file,
        "--fixed-inputs",
        r#"{"B":3}"#,
        "--limit",
        "256",
    ]);
    assert_eq!(slice["free_input_bits"], 8);
    assert_eq!(slice["evaluated_vectors"], 256);
    assert_eq!(
        slice["rows"][255]["outputs"]["Sum"],
        json!({"bits":8,"binary":"00000010","number":2})
    );
    let a_id = slice["input_pins"][0]["id"].to_string();
    let vectors = super::command(&[
        "sim",
        "truth-table",
        file,
        "--circuit",
        &slice["circuit"]["id"].to_string(),
        "--vectors",
        &json!([{(a_id):"0000000X","B":0},{"A":1,"B":"0000000E"}]).to_string(),
    ]);
    assert_eq!(vectors["rows"][0]["outputs"]["Sum"]["binary"], "XXXXXXXX");
    assert_eq!(vectors["rows"][1]["outputs"]["Sum"]["binary"], "EEEEEEEE");
    for corners in [false, true] {
        let result = super::command(&[
            "sim",
            "equiv",
            file,
            "--circuit-a",
            "Wire",
            "--circuit-b",
            "Double",
            "--four-state-corners",
            &corners.to_string(),
        ]);
        assert_eq!(result["equivalent"], !corners, "{result}");
        if corners {
            assert_eq!(result["counterexample"]["inputs"], json!({"I":"X"}));
            assert_eq!(result["counterexample"]["outputs_b"]["O"]["binary"], "E");
        }
    }
    for (tool, args, code) in [
        ("simulation_truth_table", json!({}), "resource_limit"),
        (
            "simulation_truth_table",
            json!({"vectors":[]}),
            "invalid_arguments",
        ),
        (
            "simulation_truth_table",
            json!({"vectors":[{"A":1}]}),
            "invalid_arguments",
        ),
        (
            "simulation_truth_table",
            json!({"vectors":[{"A":1,"B":0}],"fixed_inputs":{"A":1}}),
            "invalid_arguments",
        ),
        ("circuit_equivalence", json!({}), "invalid_arguments"),
        // The reversed adder output order would compare the sum to the carry.
        (
            "circuit_equivalence",
            json!({"circuit_b":"Other","match":"order"}),
            "interface_mismatch",
        ),
        (
            "circuit_equivalence",
            json!({"circuit_b":"Other","match":"explicit",
            "pin_map":{"inputs":{"A":"A","B":"A"},"outputs":{"Carry":"Carry","Sum":"Sum"}}}),
            "interface_mismatch",
        ),
        (
            "circuit_equivalence",
            json!({"circuit_b":"Wire"}),
            "interface_mismatch",
        ),
        (
            "circuit_equivalence",
            json!({"circuit_b":"Other","samples":262145}),
            "invalid_arguments",
        ),
    ] {
        let mut args = args;
        args["session"] = id.clone();
        c.send(json!({"tool":tool,"arguments":args}));
        assert_eq!(c.read()["error"]["code"], code);
    }
    c.finish();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn rooted_read_only_verification_and_sampling() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cli");
    let mut client = Client::start(&["--root", root.to_str().unwrap(), "serve", "--jobs", "4"]);
    let open = |client: &mut Client, path: &str| {
        client.tool("project_open", json!({"path":path}))["data"]["session_id"].clone()
    };
    let counter = open(&mut client, "counter.lrs");
    let args = json!({"session":counter});
    let before = client.tool("simulation_open", args.clone());
    assert_eq!(before["ok"], true);
    let before = client.tool("simulation_state", args.clone());
    let refused = client.tool(
        "circuit_equivalence",
        json!({"session":counter,"circuit_b":1}),
    );
    let evidence = &tool_error(&refused)["details"];
    assert!(
        evidence["kind"].is_string()
            && evidence["component"].is_number()
            && evidence["path"].is_array()
    );
    assert_eq!(
        tool_error(&client.tool("simulation_truth_table", args.clone()))["code"],
        "not_combinational"
    );
    assert_eq!(
        tool_error(&client.tool(
            "circuit_equivalence",
            json!({"session":counter,"other_path":"../course/single-cycle.lrs"})
        ))["code"],
        "path_outside_root"
    );
    let after = client.tool("simulation_state", args);
    assert_eq!(before, after);
    let adder = open(&mut client, "adder.lrs");
    let table = client.tool("simulation_truth_table", json!({"session":adder}));
    assert_eq!(table["data"]["evaluated_vectors"], 256, "{table}");
    let data = &table["data"];
    assert_eq!(data["output_probes"][0]["label"], "Sum");
    assert_eq!(data["rows"][53]["outputs"]["Sum"]["number"], 8);
    let path = "lumenOS/lumen_soc.lrs";
    let id = open(&mut client, path);
    let args = json!({"session":id,"circuit_a":"ControlUnit","other_path":path,"circuit_b":"ControlUnit","samples":123,"seed":42});
    let proof = client.tool("circuit_equivalence", args);
    let data = &proof["data"];
    assert_eq!(data["proof"], "sampled", "{proof}");
    assert_eq!(data["equivalent"], true);
    assert_eq!(data["free_input_bits"], 32);
    assert_eq!(data["evaluated_vectors"], 195);
    client.finish();
}

#[test]
fn a_rejected_table_releases_admission_and_preserves_the_simulation() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cli/adder.lrs");
    let mut c = Client::start(&["--memory-limit-mib", "1", "serve"]);
    let id = &cli(
        &mut c,
        json!({"tool":"project_open","arguments":{"path":path}}),
    )["session_id"];
    cli(
        &mut c,
        json!({"tool":"simulation_open","arguments":{"session":id}}),
    );
    c.data(
        "simulation_set_input",
        json!({"session":id,"label":"A","value":9}),
    );
    let state = json!({"tool":"simulation_state","arguments":{"session":id}});
    let before = cli(&mut c, state.clone());
    c.send(json!({"tool":"simulation_truth_table","arguments":{"session":id,"vectors":vec![json!({"A":5,"B":3});1024]}}));
    let error = c.read();
    assert_eq!(error["error"]["code"], "memory_limit");
    assert_eq!(error["error"]["details"]["category"], "batch");
    let table = cli(
        &mut c,
        json!({"tool":"simulation_truth_table","arguments":{"session":id,"fixed_inputs":{"A":5,"B":3}}}),
    );
    assert_eq!(table["evaluated_vectors"], 1);
    assert_eq!(table["rows"][0]["outputs"]["Sum"]["number"], 8);
    assert_eq!(cli(&mut c, state), before);
    c.finish();
}
