use super::{Board, Value, json};

fn check(board: &mut Board) {
    let report = board.call("project_check", json!({})).unwrap();
    assert_eq!(report["summary"]["errors"], 0, "{report}");
}

fn equivalent(board: &mut Board, a: &str, b: &str, count: usize) {
    let proof = board
        .call(
            "circuit_equivalence",
            json!({"circuit_a":a,"circuit_b":b,"strategy":"binary"}),
        )
        .unwrap();
    assert_eq!(proof["proof"], "exhaustive", "{proof}");
    assert_eq!(proof["evaluated_vectors"], count);
}

#[test]
fn table_synthesis_matches_msb_rows_across_forms_and_bases() {
    let mut board = Board::new();
    for (basis, form, two) in [
        ("standard", "sop", false),
        ("standard", "pos", true),
        ("nand", "sop", true),
        ("nand", "pos", false),
    ] {
        let name = format!("{basis}_{form}");
        let result = board.patch(json!([{
            "op":"synthesize_circuit","name":name,"basis":basis,"form":form,"two_input_only":two,
            "inputs":["A","B","C"],"outputs":["F","G","D","E"],
            "table":{"D":"0x0-1X11","F":"00011111","E":[0,"X","0","-",1,"x","1",1],"G":"00000001"}
        }]),false).unwrap();
        let change = &result["changes"][0];
        assert_eq!(change["mode"], "table");
        assert_eq!(change["form"], form);
        assert_eq!(change["basis"], basis);
        assert_eq!(change["two_input_only"], two);
        assert_eq!(change["counts"]["pins"], 7);
        let outputs = &change["outputs"];
        assert_eq!(outputs[0]["name"], "F");
        assert_eq!(
            outputs[0]["expression"],
            if form == "sop" {
                "B & C | A"
            } else {
                "(A | C) & (A | B)"
            }
        );
        assert_eq!(outputs[2]["expression"], "A");
        assert_eq!(outputs[3]["expression"], "A");
        let table = board
            .call(
                "simulation_truth_table",
                json!({"circuit":name,"strategy":"binary"}),
            )
            .unwrap();
        assert_eq!(table["evaluated_vectors"], 8);
        for row in table["rows"].as_array().unwrap() {
            let bit = |key: &str| row["inputs"][key].as_u64().unwrap();
            let index = (bit("A") * 4 + bit("B") * 2 + bit("C")) as usize;
            for (key, values) in [
                ("F", b"00011111"),
                ("G", b"00000001"),
                ("D", b"00001111"),
                ("E", b"00001111"),
            ] {
                assert_eq!(
                    row["outputs"][key]["number"],
                    values[index] - b'0',
                    "{name} row {index}"
                );
            }
        }
        if name != "standard_sop" {
            equivalent(&mut board, "standard_sop", &name, 8);
        }
    }
    check(&mut board);
    board.call("project_save", json!({})).unwrap();
    let bytes = std::fs::read(board.dir.0.join("board.lrs")).unwrap();
    let project = slew_file::parse_native(&bytes).unwrap();
    assert_eq!(slew_file::serialize_native(&project).unwrap(), bytes);
    for d in &project.circuits[1..] {
        let gates: Vec<_> = d
            .circuit
            .components
            .iter()
            .filter(|p| matches!(p.kind, slew_core::Kind::Gate(_)))
            .collect();
        let nand = d.name.starts_with("nand");
        assert!(
            gates
                .iter()
                .all(|p| (p.kind == slew_core::Kind::Gate(slew_core::Gate::Nand)) == nand)
        );
        assert_eq!(
            gates.iter().any(|p| p.input_count() > 2),
            matches!(d.name.as_str(), "standard_sop" | "nand_pos")
        );
    }
}

#[test]
fn expression_mode_accepts_wide_inputs_and_protocol_words_as_output_names() {
    let mut board = Board::new();
    let inputs: Vec<_> = (0..32).map(|i| format!("I{i}")).collect();
    let result = board.patch(json!([{
        "op":"synthesize_circuit","name":"Wide","inputs":inputs,"outputs":["op","circuit","guard"],
        "expressions":{"op":inputs.join("^"),"guard":"!I31","circuit":"I0+I1"}
    }]),false).unwrap();
    let change = &result["changes"][0];
    assert_eq!(change["mode"], "expressions");
    assert!(change.get("form").is_none());
    assert_eq!(change["inputs"].as_array().unwrap().len(), 32);
    assert_eq!(change["outputs"][0]["expression"], inputs.join(" ^ "));
    assert_eq!(change["outputs"][1]["expression"], "I0 | I1");
    assert_eq!(change["outputs"][2]["expression"], "~I31");
    check(&mut board);
    let vector: serde_json::Map<_, _> = inputs
        .iter()
        .map(|n| (n.clone(), json!(u8::from(n == "I31"))))
        .collect();
    let result = board
        .call(
            "simulation_truth_table",
            json!({"circuit":"Wide","strategy":"vectors","vectors":[vector]}),
        )
        .unwrap();
    assert_eq!(result["rows"][0]["outputs"]["op"]["number"], 1);
    assert_eq!(result["rows"][0]["outputs"]["guard"]["number"], 0);
}

#[test]
fn alias_wires_immediately_and_replacement_preserves_parent_contacts_and_pin_identity() {
    let mut board = Board::new();
    let result = board.patch(json!([
        {"op":"synthesize_circuit","name":"Cell","alias":"cell","inputs":["A","B"],"outputs":["Y"],"table":{"Y":"0110"}},
        {"op":"set_appearance","circuit_alias":"cell","width":100,"height":80,"ports":[
            {"pin":{"label":"A"},"position":[0,20]},{"pin":{"label":"B"},"position":[0,60]},
            {"pin":{"label":"Y"},"position":[100,40]}]},
        {"op":"add_component","circuit":1,"kind":"Subcircuit","alias":"u","circuit_target_alias":"cell","position":[200,100]},
        {"op":"add_component","circuit":1,"kind":"Pin","alias":"a","position":[0,120],"properties":{"label":"A"}},
        {"op":"add_component","circuit":1,"kind":"Pin","alias":"b","position":[0,160],"properties":{"label":"B"}},
        {"op":"add_component","circuit":1,"kind":"Pin","alias":"y","position":[500,140],"properties":{"label":"Y","output":true,"facing":"west"}},
        {"op":"connect_ports","circuit":1,"from":{"alias":"a","port":0},"to":{"alias":"u","port":"A"}},
        {"op":"connect_ports","circuit":1,"from":{"alias":"b","port":0},"to":{"alias":"u","port":"B"}},
        {"op":"connect_ports","circuit":1,"from":{"alias":"u","port":"Y"},"to":{"alias":"y","port":0}}
    ]),false).unwrap();
    let created = &result["changes"][0];
    assert_eq!(created["replaced"], false);
    assert_eq!(created["form"], "sop");
    assert_eq!(created["basis"], "standard");
    assert_eq!(created["two_input_only"], false);
    check(&mut board);
    equivalent(&mut board, "main", "Cell", 4);
    let before = board.snapshot();
    let bad = json!({"op":"synthesize_circuit","circuit":2,"replace":true,"inputs":["A"],"outputs":["Y"],"expressions":{"Y":"A"}});
    let err = board.patch(json!([bad]), false).unwrap_err();
    assert_eq!(err.details["field_path"], "replace");
    assert_eq!(err.details["circuit"], 1);
    assert_eq!(board.snapshot(), before);

    let op = json!({"op":"synthesize_circuit","circuit_agent_id":created["circuit_agent_id"],"replace":true,
        "inputs":["B","A"],"outputs":["Y"],"expressions":{"Y":"B & A"},"basis":"nand"});
    let planned = board.call("project_plan", json!({"op":op})).unwrap();
    assert_eq!(planned["resolved_op"]["circuit"], 2);
    assert!(planned["resolved_op"].get("circuit_agent_id").is_none());
    let replaced = board.patch(json!([op]), false).unwrap();
    let change = &replaced["changes"][0];
    assert_eq!(planned["proposal"], *change);
    assert_eq!(change["replaced"], true);
    for key in ["id", "agent_id"] {
        assert_eq!(change["inputs"][1][key], created["inputs"][0][key]);
        assert_eq!(change["inputs"][0][key], created["inputs"][1][key]);
        assert_eq!(change["outputs"][0][key], created["outputs"][0][key]);
    }
    let after = board.snapshot();
    assert_eq!(before["circuits"][0], after["circuits"][0]);
    for field in ["agent_id", "appearance", "interface_ports"] {
        assert_eq!(before["circuits"][1][field], after["circuits"][1][field]);
    }
    let objects = replaced["identity"]["objects"].as_array().unwrap();
    let removed = objects.iter().filter(|o| o["present"] == false).count();
    assert_eq!(
        removed as u64,
        created["counts"]["gates"].as_u64().unwrap() + created["counts"]["wires"].as_u64().unwrap()
    );
    assert_eq!(
        replaced["identity"]["lineage"].as_array().unwrap().len(),
        removed
    );
    check(&mut board);
    equivalent(&mut board, "main", "Cell", 4);
}

#[test]
fn plan_and_dry_run_match_guarded_replay_including_journal_and_netlist() {
    let mut board = Board::new();
    let before = board.snapshot();
    let inspect = json!(["check", "metrics", "diff", "netlist"]);
    let op = json!({"op":"synthesize_circuit","name":"Buffer","alias":"buf","inputs":["X"],"outputs":["Y","Z"],
        "table":{"Y":"01","Z":"x-"}});
    let plan = board
        .call("project_plan", json!({"op":op,"inspect":inspect}))
        .unwrap();
    let mut args = json!({"ops":[plan["resolved_op"]],"inspect":inspect,"guard":{"revision":plan["base_revision"]},"dry_run":true});
    let dry = board.call("project_patch", args.clone()).unwrap();
    assert_eq!(board.snapshot(), before);
    args["dry_run"] = false.into();
    let committed = board.call("project_patch", args.clone()).unwrap();
    assert_eq!(committed["changes"][0], plan["proposal"]);
    assert_eq!(committed["changes"], dry["changes"]);
    assert_eq!(committed["identity"], dry["identity"]);
    for key in ["check", "metrics", "diff", "netlist", "final"] {
        assert!(!plan[key].is_null());
        assert_eq!(plan[key], committed[key]);
        assert_eq!(plan[key], dry[key]);
    }
    assert_eq!(
        board.call("project_patch", args).unwrap_err().code,
        "conflict"
    );
    let counts = &plan["proposal"]["counts"];
    assert_eq!(counts["gates"], 0);
    let objects = committed["identity"]["objects"].as_array().unwrap();
    assert_eq!(
        objects.len() as u64,
        2 + counts["components"].as_u64().unwrap() + counts["wires"].as_u64().unwrap()
    );
    for (i, o) in objects.iter().enumerate().skip(1) {
        assert_eq!(o["present"], true);
        assert!(
            committed["identity"]["operations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["role"] == "create" && e["object"] == i)
        );
    }
}

#[test]
fn malformed_synthesis_is_indexed_and_rolls_back_the_prefix() {
    let mut board = Board::new();
    let before = board.snapshot();
    let names = |n| (0..n).map(|i| format!("I{i}")).collect::<Vec<_>>();
    for fields in [
        json!({"circuit":1,"table":{"Y":"01"}}),
        json!({"circuit":1,"replace":false,"table":{"Y":"01"}}),
        json!({"circuit":1,"replace":true,"alias":"temp","table":{"Y":"01"}}),
        json!({"name":"Bad","replace":true,"table":{"Y":"01"}}),
        json!({"name":"Bad","circuit":1,"table":{"Y":"01"}}),
        json!({"circuit":1,"circuit_alias":"tmp","replace":true,"table":{"Y":"01"}}),
        json!({"table":{"Y":"01"}}),
        json!({"name":"Bad"}),
        json!({"name":"Bad","expressions":{"Y":"A"},"table":{"Y":"01"}}),
        json!({"name":"Bad","expressions":{"Y":"A"},"form":"sop"}),
        json!({"name":"Bad","expressions":{"Y":"A & ("}}),
        json!({"name":"Bad","expressions":{"Y":"B"}}),
        json!({"name":"Bad","expressions":{"Z":"A"}}),
        json!({"name":"Bad","expressions":{"Y":"A","Z":"A"}}),
        json!({"name":"Bad","table":{"Z":"01"}}),
        json!({"name":"Bad","table":{"Y":"01","Z":"01"}}),
        json!({"name":"Bad","table":{"Y":"0"}}),
        json!({"name":"Bad","table":{"Y":[0,1,1]}}),
        json!({"name":"Bad","table":{"Y":"0E"}}),
        json!({"name":"Bad","table":{"Y":[true,"0"]}}),
        json!({"name":"Bad","table":{"Y":[2,0]}}),
        json!({"name":"Bad","table":{"Y":[null,1]}}),
        json!({"name":"Bad","table":{"Y":[0,"01"]}}),
        json!({"name":"Bad","table":[["Y","01"]]}),
        json!({"name":"Bad","table":{"Y":"01"},"basis":null}),
        json!({"name":"Bad","table":{"Y":"01"},"alias":null}),
        json!({"name":"Bad","table":{"Y":"01"},"form":null}),
        json!({"name":"Bad","table":{"Y":"01"},"expressions":null}),
        json!({"name":"Bad","table":{"Y":"01"},"other":true}),
        json!({"name":"Bad","table":{"Y":"01"},"form":"dnf"}),
        json!({"name":"Bad","table":{"Y":"01"},"basis":"nor"}),
        json!({"name":"Bad","table":{"Y":"01"},"inputs":[]}),
        json!({"name":"Bad","table":{"Y":"01"},"outputs":[]}),
        json!({"name":"Bad","table":{"Y":"01"},"inputs":["1"]}),
        json!({"name":"Bad","table":{"Y":"01"},"outputs":["A"]}),
        json!({"name":"Bad","table":{"Y":"01"},"outputs":["Y","Y"]}),
        json!({"name":"Bad","table":{"Y":"0001"},"inputs":["A","A"]}),
        json!({"name":"Bad","table":{"Y":"0".repeat(8192)},"inputs":names(13)}),
        json!({"name":"Bad","expressions":{"Y":"I0"},"inputs":names(33)}),
        json!({"name":"Bad","expressions":{"Y":"A"},"outputs":names(33)}),
    ] {
        let mut op: Value = json!({"op":"synthesize_circuit","inputs":["A"],"outputs":["Y"]});
        op.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let err = board
            .patch(
                json!([{"op":"add_circuit","name":"Prefix","alias":"tmp"},op]),
                false,
            )
            .unwrap_err();
        assert_eq!(err.code, "invalid_arguments", "{op}");
        assert_eq!(err.details["op_index"], 1);
        assert_eq!(err.details["attribution"], "exact");
        assert_eq!(board.snapshot(), before);
    }
}

#[test]
fn size_and_generation_budgets_fail_atomically() {
    let mut board = Board::new();
    let before = board.snapshot();
    let inputs: Vec<_> = (0..8).map(|i| format!("I{i}")).collect();
    let parity: String = (0..256u32)
        .map(|i| if i.count_ones() % 2 == 0 { '0' } else { '1' })
        .collect();
    for spec in [
        json!({"expressions":{"Y":"I0".repeat(8193)}}),
        json!({"table":{"Y":parity},"two_input_only":true}),
    ] {
        let mut op: Value = json!({"op":"synthesize_circuit","inputs":inputs,"outputs":["Y"],"circuit":1,"replace":true});
        op.as_object_mut()
            .unwrap()
            .extend(spec.as_object().unwrap().clone());
        let e = board.call("project_plan", json!({"op":op})).unwrap_err();
        assert_eq!(e.code, "resource_limit");
        assert_eq!(e.details["op_index"], 0);
    }
    assert_eq!(board.snapshot(), before);
}

#[test]
fn compact_control_unit_is_clean_and_binary_equivalent() {
    let mut board = Board::new();
    let mut height = Vec::new();
    for (name, style) in [("Standard", "standard"), ("ControlUnit", "compact")] {
        let result = board.patch(json!([{
            "op":"synthesize_circuit","name":name,"form":"sop","style":style,
            "inputs":["Op3","Op2","Op1","Op0"],
            "outputs":["RegWrite","AluOp0","AluOp1","AluSrcImm","MemWrite","MemToReg","Branch","Halt"],
            "table":{
                "RegWrite":"1111111110000000","AluOp0":"0101010101010101",
                "AluOp1":"0011001100110011","AluSrcImm":"0000111100001111",
                "MemWrite":"0000000001000000","MemToReg":"0000000010000000",
                "Branch":"0000000000110000","Halt":"0000000000001111"
            }
        }]),false).unwrap();
        assert_eq!(result["changes"][0]["style"], style);
        let report = board
            .call(
                "project_metrics",
                json!({"circuit":name,"labels":"measured"}),
            )
            .unwrap();
        let sheet = &report["circuits"][0];
        let bounds = &sheet["bounds"];
        height.push(bounds[1][1].as_i64().unwrap() - bounds[0][1].as_i64().unwrap());
        for issue in [
            "overlapping_components",
            "wire_body_collisions",
            "dangling_wire_ends",
            "boundary_hugging_wires",
            "label_overlaps",
            "wire_label_collisions",
        ] {
            assert_eq!(sheet["layout"][issue], json!([]), "{style} {issue}");
        }
    }
    assert!(height[1] * 5 <= height[0] * 3, "{height:?}");
    check(&mut board);
    equivalent(&mut board, "Standard", "ControlUnit", 16);
}

#[test]
fn compact_direct_rows_keep_reverse_fanout_and_constants_separate() {
    let mut board = Board::new();
    for (name, style) in [("Standard", "standard"), ("Compact", "compact")] {
        let result = board
            .patch(
                json!([{
                    "op":"synthesize_circuit","name":name,"style":style,
                    "inputs":["A","B","C","D"], "outputs":["Y","Z","Hi","Lo","W","V","X"],
                    "expressions":{"Y":"D","Z":"C","Hi":"1","Lo":"0","W":"B","V":"A","X":"D"}
                }]),
                false,
            )
            .unwrap();
        if style == "compact" {
            for (i, pin) in result["changes"][0]["outputs"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
            {
                assert_eq!(pin["position"][1], 80 + i * 40);
            }
            let report = board
                .call(
                    "project_metrics",
                    json!({"circuit":name,"labels":"measured"}),
                )
                .unwrap();
            for issue in [
                "overlapping_components",
                "wire_body_collisions",
                "dangling_wire_ends",
                "boundary_hugging_wires",
            ] {
                assert_eq!(report["totals"][issue], 0, "{issue}");
            }
        }
    }
    check(&mut board);
    equivalent(&mut board, "Standard", "Compact", 16);
}

#[test]
fn compact_opcode_decoder_shares_terms_and_preserves_every_output() {
    let flags: [&[usize]; 14] = [
        &[3, 19, 23, 51, 55, 103, 111],
        &[3],
        &[35],
        &[99],
        &[103, 111],
        &[103],
        &[51],
        &[19],
        &[35, 23, 55],
        &[99, 23, 55],
        &[111],
        &[3, 55],
        &[103, 111, 55],
        &[23],
    ];
    let inputs: Vec<_> = (0..7).rev().map(|i| format!("B{i}")).collect();
    let outputs: Vec<_> = (0..flags.len()).map(|i| format!("Y{i}")).collect();
    let mut table = json!({});
    for (codes, name) in flags.iter().zip(&outputs) {
        table[name] = (0..128)
            .map(|v| json!(u8::from(codes.contains(&v))))
            .collect();
    }
    let mut b = Board::new();
    for basis in ["standard", "nand"] {
        for form in ["sop", "pos"] {
            for two in [false, true] {
                let name = format!("{basis}_{form}_{two}");
                let op = json!({"op":"synthesize_circuit","name":name,"style":"compact",
                    "basis":basis,"form":form,"two_input_only":two,"inputs":inputs,"outputs":outputs,"table":table});
                let result = b.patch(json!([op]), false).unwrap();
                let change = &result["changes"][0];
                let report = b
                    .call(
                        "project_metrics",
                        json!({"circuit":name,"labels":"measured"}),
                    )
                    .unwrap();
                let sheet = &report["circuits"][0];
                assert_eq!(change["estimated_crossings"], sheet["wire_crossings"]);
                assert_eq!(change["estimated_wires"], sheet["wires"]);
                if name == "standard_sop_false" {
                    assert!(change["shared_terms"].as_u64().unwrap() > 0);
                    assert!(change["shared_inverters"].as_u64().unwrap() > 0);
                    assert!(
                        change["estimated_crossings"].as_u64().unwrap() < 270,
                        "{change}"
                    );
                }
                for issue in [
                    "overlapping_components",
                    "wire_body_collisions",
                    "dangling_wire_ends",
                    "boundary_hugging_wires",
                    "label_overlaps",
                    "wire_label_collisions",
                ] {
                    assert_eq!(sheet["layout"][issue], json!([]), "{name} {issue}");
                }
                let truth = b
                    .call(
                        "simulation_truth_table",
                        json!({"circuit":name,"strategy":"binary"}),
                    )
                    .unwrap();
                assert_eq!(truth["evaluated_vectors"], 128);
                for row in truth["rows"].as_array().unwrap() {
                    let code = inputs.iter().fold(0usize, |v, i| {
                        v * 2 + row["inputs"][i].as_u64().unwrap() as usize
                    });
                    for (codes, n) in flags.iter().zip(&outputs) {
                        assert_eq!(
                            row["outputs"][n]["number"],
                            u8::from(codes.contains(&code)),
                            "{name} {code} {n}"
                        );
                    }
                }
            }
        }
    }
}
