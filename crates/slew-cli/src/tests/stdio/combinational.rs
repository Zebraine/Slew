use super::{Client, tool_error};
use serde_json::{Value, json};
use slew_core::{Arithmetic, Circuit, Component, Gate, Kind, Point, Project};

#[test]
fn w6_check_scope_is_strict_and_matches_the_shell() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/counter.lrs");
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
    let proof = super::command(&["sim", "equivalence", file, "--circuit-b", "Other"]);
    assert_eq!(proof["vector_counts"]["binary"], 65536);
    assert_eq!(proof["match"], "labels");
    assert_eq!(proof["strategy"], "binary");
    assert_eq!(proof["four_state_corners"], false);
    assert_eq!(proof["vector_counts"]["corners"], 0);
    assert!(proof.get("seed").is_none());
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
        "--strategy",
        "vectors",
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
        "equivalence",
        file,
        "--circuit-b",
        "Bug",
        "--match",
        "explicit",
        "--pin-map",
        r#"{"inputs":{"A":"B","B":"A"},"outputs":{"Carry":"Carry","Sum":"Sum"}}"#,
        "--max-counterexamples",
        "3",
    ]);
    assert_eq!(multi["pairings"]["inputs"][0]["b"], "B");
    assert_eq!(multi["match"], "explicit");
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
    let bad = super::command(&["sim", "equivalence", file, file, "--circuit-b", "Bug"]);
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
        "--max-rows",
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
        "--strategy",
        "vectors",
        "--vectors",
        &json!([{(a_id):"0000000X","B":0},{"A":1,"B":"0000000E"}]).to_string(),
    ]);
    assert_eq!(vectors["rows"][0]["outputs"]["Sum"]["binary"], "XXXXXXXX");
    assert_eq!(vectors["rows"][1]["outputs"]["Sum"]["binary"], "EEEEEEEE");
    for corners in [false, true] {
        let result = super::command(&[
            "sim",
            "equivalence",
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
            json!({"strategy":"vectors","vectors":[]}),
            "invalid_arguments",
        ),
        (
            "simulation_truth_table",
            json!({"strategy":"vectors","vectors":[{"A":1}]}),
            "invalid_arguments",
        ),
        (
            "simulation_truth_table",
            json!({"strategy":"vectors","vectors":[{"A":1,"B":0}],"fixed_inputs":{"A":1}}),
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
            json!({"circuit_b":"Other","strategy":"sampled","samples":262145}),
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
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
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
            json!({"session":counter,"other_path":"../outside.lrs"})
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
    let path = "lumen_soc.lrs";
    let id = open(&mut client, path);
    let args = json!({"session":id,"circuit_a":"ControlUnit","other_path":path,"circuit_b":"ControlUnit","strategy":"sampled","four_state_corners":true,"samples":123,"seed":42});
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
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/adder.lrs");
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
    c.send(json!({"tool":"simulation_truth_table","arguments":{"session":id,"strategy":"vectors","vectors":vec![json!({"A":5,"B":3});1024]}}));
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

fn verification_project() -> (Client, Value, std::path::PathBuf) {
    let mut project = fixture();
    for (name, labels) in [
        ("Blank", ["", "B", "C"]),
        ("Whitespace", ["  ", "B", "C"]),
        ("Duplicate", ["A", "A", "C"]),
        ("Both", ["A", "B", "B"]),
        ("Named", ["A", "B", "C"]),
    ] {
        let id = project.add(name.into()).unwrap();
        let c = &mut project.circuit_mut(id).unwrap().circuit;
        pin(c, Point::ZERO, labels[0], 1, false);
        pin(c, Point::new(0, 100), labels[1], 1, false);
        pin(c, Point::ZERO, labels[2], 1, true);
    }
    for (name, bits, outputs) in [
        ("Full", 18, 1),
        ("Over", 19, 1),
        ("Heavy", 18, 120),
        ("Wide", 32, 1),
    ] {
        let id = project.add(name.into()).unwrap();
        let c = &mut project.circuit_mut(id).unwrap().circuit;
        pin(c, Point::ZERO, "A", bits, false);
        if name == "Wide" {
            pin(c, Point::new(0, 100), "B", 32, false);
        }
        for i in 0..outputs {
            pin(c, Point::ZERO, &format!("Y{i}"), bits, true);
        }
    }
    let path = std::env::temp_dir().join(format!(
        "verification-{:016x}.lrs",
        getrandom::u64().unwrap()
    ));
    std::fs::write(&path, super::memory_project::native(project)).unwrap();
    let mut client = Client::start(&["serve"]);
    let session = client.data("project_open", json!({"path":path}))["session_id"].take();
    (client, session, path)
}

const EQUIVALENCE: &str = "circuit_equivalence";
const TABLE: &str = "simulation_truth_table";

#[test]
fn w10_labels_never_fall_back_and_options_are_exclusive() {
    let (mut c, id, path) = verification_project();
    for name in ["Blank", "Whitespace", "Duplicate", "Both"] {
        for (a, b) in [(name, name), (name, "Named"), ("Named", name)] {
            let args = json!({"session":id,"circuit_a":a,"circuit_b":b,"plan_only":true});
            let error = tool_error(&c.tool(EQUIVALENCE, args));
            assert_eq!(error["code"], "interface_mismatch", "{a} vs {b}");
            assert_eq!(error["details"]["match"], "labels");
        }
        let order = c.data(
            EQUIVALENCE,
            json!({"session":id,"circuit_a":name,"circuit_b":"Named","match":"order"}),
        );
        assert_eq!(order["match"], "order");
        assert_eq!(order["equivalent"], true);
    }
    let explicit = c.data(
        EQUIVALENCE,
        json!({"session":id,"circuit_a":"Duplicate","circuit_b":"Named",
        "match":"explicit","pin_map":{"1":"A","2":"B","C":"C"},"plan_only":true}),
    );
    assert_eq!(explicit["match"], "explicit");
    assert_eq!(explicit["pairings"]["inputs"][1]["b"], "B");
    for mut args in [
        json!({"match":"auto"}),
        json!({"match":"explicit"}),
        json!({"pin_map":{}}),
        json!({"match":"order","pin_map":{}}),
        json!({"samples":1}),
        json!({"seed":1}),
        json!({"strategy":"sampled","vectors":[{"I":0}]}),
        json!({"strategy":"sampled","samples":0}),
        json!({"strategy":"sampled","samples":262145}),
        json!({"strategy":"vectors","vectors":[{"I":0}],"samples":1}),
        json!({"strategy":"vectors","vectors":[{"I":0}],"seed":0}),
    ] {
        args["session"] = id.clone();
        args["circuit_a"] = "Wire".into();
        args["circuit_b"] = "Wire".into();
        assert_eq!(
            tool_error(&c.tool(EQUIVALENCE, args.clone()))["code"],
            "invalid_arguments",
            "{args}"
        );
    }
    for args in [
        json!({"strategy":"sampled"}),
        json!({"limit":1}),
        json!({"max_rows":0}),
        json!({"max_rows":4097}),
    ] {
        let mut args = args;
        args["session"] = id.clone();
        assert_eq!(
            tool_error(&c.tool(TABLE, args))["code"],
            "invalid_arguments"
        );
    }
    c.finish();
    std::fs::remove_file(path).unwrap();
}

fn verification_args(tool: &str, id: &Value, circuit: &str, mut args: Value) -> Value {
    args["session"] = id.clone();
    if tool == TABLE {
        args["circuit"] = circuit.into();
    } else {
        args["circuit_a"] = circuit.into();
        args["circuit_b"] = circuit.into();
    }
    args
}

#[test]
fn w10_preflight_charges_binary_corners_and_work_before_evaluation() {
    let (mut c, id, path) = verification_project();
    for tool in [EQUIVALENCE, TABLE] {
        for (name, corners, count, within_work) in [
            ("Full", false, 262144, true),
            ("Full", true, 262146, true),
            ("Over", false, 524288, true),
            ("Heavy", false, 262144, false),
        ] {
            let mut args = verification_args(
                tool,
                &id,
                name,
                json!({"plan_only":true,"four_state_corners":corners}),
            );
            if tool == TABLE {
                args["rows"] = "abnormal".into();
            }
            let plan = c.data(tool, args.clone());
            assert_eq!(plan["strategy"], "binary");
            assert_eq!(plan["max_evaluated"], 262144);
            assert_eq!(plan["planned_total"], count);
            assert_eq!(
                plan["planned_vectors"]["corners"],
                if corners { 2 } else { 0 }
            );
            assert_eq!(plan["within_work_budget"], within_work);
            assert_eq!(
                plan["work_estimate"].as_u64().unwrap() <= 512_000_000,
                within_work
            );
            assert_eq!(plan["within_budget"], count <= 262144 && within_work);
            assert_eq!(plan["evaluated_vectors"], 0);
            for key in [
                "equivalent",
                "rows",
                "counterexample",
                "proof",
                "vector_counts",
            ] {
                assert!(plan.get(key).is_none());
            }
            args["plan_only"] = false.into();
            if plan["within_budget"] == false {
                let error = tool_error(&c.tool(tool, args));
                assert_eq!(error["code"], "resource_limit");
                for key in [
                    "strategy",
                    "free_input_bits",
                    "planned_total",
                    "planned_vectors",
                    "max_evaluated",
                    "within_work_budget",
                ] {
                    assert_eq!(error["details"][key], plan[key]);
                }
            } else {
                let result = c.data(tool, args);
                assert_eq!(result["evaluated_vectors"], 262144);
                if tool == TABLE {
                    assert_eq!(result["returned_rows"], 0);
                    assert_eq!(result["truncated"], false);
                } else {
                    assert_eq!(result["proof"], "exhaustive");
                }
            }
        }
        let wide = c.data(
            tool,
            verification_args(
                tool,
                &id,
                "Wide",
                json!({"plan_only":true,"four_state_corners":true}),
            ),
        );
        assert_eq!(wide["planned_vectors"]["binary"], "0x10000000000000000");
        assert_eq!(wide["planned_total"], "0x10000000000000006");
        assert_eq!(wide["within_budget"], false);
    }
    c.finish();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn w10_explicit_vectors_validate_in_full_and_obey_both_limits() {
    let (mut c, id, path) = verification_project();
    for tool in [EQUIVALENCE, TABLE] {
        let args = |v| verification_args(tool, &id, "Wire", v);
        for invalid in [
            json!({"strategy":"auto"}),
            json!({"strategy":"vectors"}),
            json!({"vectors":[{"I":0}]}),
            json!({"strategy":"vectors","vectors":[]}),
            json!({"strategy":"vectors","vectors":[{"I":"X"}],"four_state_corners":true}),
            json!({"max_evaluated":0}),
            json!({"max_evaluated":262145}),
            json!({"plan_only":null}),
        ] {
            assert_eq!(
                tool_error(&c.tool(tool, args(invalid)))["code"],
                "invalid_arguments"
            );
        }
        for plan_only in [true, false] {
            let mut invalid = args(
                json!({"strategy":"vectors","plan_only":plan_only,"vectors":[{"I":"X"},{"I":"XE"}]}),
            );
            if tool == EQUIVALENCE {
                invalid["circuit_b"] = "Double".into();
            }
            let err = tool_error(&c.tool(tool, invalid));
            assert_eq!(err["code"], "invalid_arguments");
            assert_eq!(err["details"]["vector"], 1);
        }
        let mut request = args(
            json!({"strategy":"vectors","max_evaluated":2,"vectors":[{"I":"X"},{"I":1},{"I":"E"}]}),
        );
        let error = tool_error(&c.tool(tool, request.clone()));
        assert_eq!(error["code"], "resource_limit");
        assert_eq!(error["details"]["planned_total"], 3);
        request["plan_only"] = true.into();
        let plan = c.data(tool, request.clone());
        assert_eq!(
            plan["planned_vectors"],
            json!({"binary":0,"corners":0,"samples":0,"explicit_vectors":3})
        );
        assert_eq!(plan["within_budget"], false);
        request["plan_only"] = false.into();
        request["max_evaluated"] = 3.into();
        if tool == EQUIVALENCE {
            let proof = c.data(tool, request);
            assert_eq!(proof["proof"], "vectors");
            assert_eq!(proof["vector_counts"], plan["planned_vectors"]);
            continue;
        }
        request["max_rows"] = 1.into();
        assert_eq!(
            tool_error(&c.tool(tool, request.clone()))["code"],
            "resource_limit"
        );
        request["rows"] = "abnormal".into();
        for (limit, truncated) in [(1, true), (2, false)] {
            request["max_rows"] = limit.into();
            let result = c.data(tool, request.clone());
            assert_eq!(result["evaluated_vectors"], 3);
            assert_eq!(result["returned_rows"], limit);
            assert_eq!(result["rows"][0]["inputs"]["I"], "X");
            assert_eq!(result["truncated"], truncated);
        }
    }
    c.finish();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn w10_shell_reports_exact_plans_and_distinct_coverage() {
    let (mut c, id, path) = verification_project();
    let file = path.to_str().unwrap();
    let table = super::command(&["sim", "truth-table", file, "--plan-only", "--max-rows", "1"]);
    assert_eq!(table["max_evaluated"], 1);
    assert_eq!(table["planned_total"], 65536);
    assert_eq!(table["within_budget"], false);
    let corners = super::command(&[
        "sim",
        "truth-table",
        file,
        "--circuit",
        "Wire",
        "--four-state-corners",
        "--rows",
        "abnormal",
        "--max-rows",
        "1",
        "--max-evaluated",
        "4",
    ]);
    assert_eq!(corners["truncated"], true);
    assert_eq!(corners["rows"][0]["inputs"]["I"], "X");
    let sampled = super::command(&[
        "sim",
        "equivalence",
        file,
        "--circuit-a",
        "Wire",
        "--circuit-b",
        "Wire",
        "--strategy",
        "sampled",
        "--seed",
        "42",
        "--samples",
        "3",
        "--max-evaluated",
        "13",
        "--four-state-corners",
    ]);
    assert_eq!(sampled["proof"], "sampled");
    assert_eq!(sampled["seed"], 42);
    assert_eq!(sampled["evaluated_vectors"], 13);
    assert_eq!(
        sampled["vector_counts"],
        json!({"binary":8,"corners":2,"samples":3,"explicit_vectors":0})
    );
    let plan = super::command(&[
        "sim",
        "equivalence",
        file,
        "--circuit-a",
        "Wire",
        "--circuit-b",
        "Wire",
        "--plan-only",
        "--strategy",
        "sampled",
        "--match",
        "order",
    ]);
    assert_eq!(plan["planned_total"], 16392);
    assert_eq!(plan["match"], "order");
    assert_eq!(plan["seed"], 1);
    for (samples, budget) in [(3, 12), (262144, 262144)] {
        let error = tool_error(&c.tool(EQUIVALENCE, verification_args(EQUIVALENCE, &id, "Wire",
            json!({"strategy":"sampled","four_state_corners":true,"samples":samples,"max_evaluated":budget}))));
        assert_eq!(error["code"], "resource_limit");
        assert_eq!(error["details"]["planned_total"], samples + 10);
    }
    let diff = super::command(&[
        "sim",
        "equivalence",
        file,
        "--circuit-a",
        "Wire",
        "--circuit-b",
        "Double",
        "--strategy",
        "vectors",
        "--vectors",
        r#"[{"I":"X"},{"I":"E"}]"#,
    ]);
    assert_eq!(diff["proof"], "counterexample");
    assert_eq!(diff["planned_vectors"]["explicit_vectors"], 2);
    assert_eq!(diff["vector_counts"]["explicit_vectors"], 1);
    for args in [
        vec!["truth-table", file, "--limit", "1"],
        vec!["equivalence", file, file, "--match", "auto"],
    ] {
        let out = std::process::Command::new(super::BIN)
            .arg("sim")
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(
            tool_error(&serde_json::from_slice(&out.stdout).unwrap())["code"],
            "invalid_arguments"
        );
    }
    c.finish();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn slice_then_reduce_matches_a_nor_inverter_on_every_lane() {
    let mut project = Project::default();
    let other = project.add("Equivalent".into()).unwrap();
    for id in [project.main, other] {
        let c = &mut project.circuit_mut(id).unwrap().circuit;
        pin(c, Point::ZERO, "Data", 4, false);
        let mut slice = Component::new(Kind::BitSlice, Point::new(40, 0));
        slice.input_bits = 4;
        slice.bit_slice.lsb = 1;
        slice.bits = 2;
        c.add_component(slice);
        let mut reduction = Component::new(Kind::ReductionGate, Point::new(80, 0));
        reduction.bits = 2;
        let mut output = reduction.position;
        if id == other {
            reduction.reduction.op = slew_core::ReductionOp::Nor;
            let invert = Component::new(Kind::Gate(Gate::Not), Point::new(100, 0));
            output = invert.position;
            c.add_component(invert);
        }
        c.add_component(reduction);
        pin(c, output, "Any", 1, true);
    }
    let path = std::env::temp_dir().join(format!("reduce-{:016x}.lrs", getrandom::u64().unwrap()));
    std::fs::write(&path, super::memory_project::native(project)).unwrap();
    let file = path.to_str().unwrap();
    let table = super::command(&["sim", "truth-table", file]);
    assert_eq!(table["evaluated_vectors"], 16);
    for row in table["rows"].as_array().unwrap() {
        let data = row["inputs"]["Data"].as_u64().unwrap();
        assert_eq!(row["outputs"]["Any"]["number"], u64::from(data & 6 != 0));
    }
    let proof = super::command(&["sim", "equiv", file, "--circuit-b", "Equivalent"]);
    assert_eq!(proof["proof"], "exhaustive");
    assert_eq!(proof["evaluated_vectors"], 16);
    std::fs::remove_file(path).unwrap();
}
