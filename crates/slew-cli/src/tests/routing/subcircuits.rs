use super::{Board, Request, json};

#[test]
fn w4_recipe_replays_all_four_sides_without_snapshot_inference() {
    let mut board = Board::new();
    let reply = board.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"properties":{"label":"A"}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,60],"properties":{"label":"B"}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,120],"properties":{"label":"S"}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[100,0],"properties":{"label":"Y","output":true}},
        {"op":"set_appearance","circuit":1,"width":140,"height":80,"title":"Select","fill":[1,2,3],"stroke":[5,6,7],
            "ports":[{"pin":{"label":"Y"},"side":"east","offset":40},{"pin":{"label":"B"},"position":[60,0]},
                     {"pin":{"label":"S"},"side":"south","offset":100},{"pin":{"label":"A"},"side":"west"}]}
    ]),false).unwrap();
    let before = board.snapshot();
    let circuit = &before["circuits"][0];
    let symbol = &circuit["appearance"];
    assert_eq!(symbol["kind"], "custom");
    assert_eq!(symbol["shape_count"], 6);
    assert_eq!(symbol["local_bounds"], circuit["interface_bounds"]);
    assert_eq!(symbol["drawing_bounds"], json!([[0, 0], [140, 80]]));
    let set = &reply["changes"][4];
    assert_eq!(set["slots"], symbol["ports"]);
    assert_eq!(set["generated_pins"], json!([1]));
    assert_eq!(set["require_all_pins"], true);
    for (i, (side, at)) in [
        ("west", [0, 10]),
        ("north", [60, 0]),
        ("south", [100, 80]),
        ("east", [140, 40]),
    ]
    .into_iter()
    .enumerate()
    {
        let port = &symbol["ports"][i];
        assert_eq!(port["geometric_side"], side);
        assert_eq!(port["agent_id"], circuit["components"][i]["agent_id"]);
        assert_eq!(port["drawing"], json!(at));
        assert_eq!(port["editable_drawing"], port["drawing"]);
        assert_eq!(port["drawing"], port["offset"]);
    }
    let mut recipe = set["recipe"].clone();
    for field in ["width", "height", "title", "fill", "stroke", "pin_labels"] {
        assert!(symbol.get(field).is_none());
        assert!(recipe.get(field).is_some());
    }
    assert_eq!(recipe["title"], "Select");
    recipe["op"] = "set_appearance".into();
    recipe["circuit"] = 1.into();
    recipe["replace_artwork"] = true.into();
    board.patch(json!([recipe]), false).unwrap();
    assert_eq!(board.snapshot(), before);
}

#[test]
fn symbol_layout_binds_pins_and_keeps_parent_wires_across_save_and_reset() {
    let mut board = Board::new();
    let ops = json!([
        {"op":"add_circuit","name":"Cell","alias":"cell"},
        {"op":"add_component","circuit_alias":"cell","kind":"Pin","position":[0,0],"properties":{"label":"Data"}},
        {"op":"add_component","circuit_alias":"cell","kind":"Pin","position":[0,60],"properties":{"label":"Enable"},"alias":"en"},
        {"op":"add_component","circuit_alias":"cell","kind":"Pin","position":[100,0],"properties":{"label":"Result","output":true,"facing":"west"}},
        {"op":"set_appearance","circuit_alias":"cell","width":140,"height":80,"title":"Mux","require_all_pins":false,"fill":[1,2,3],"stroke":[5,6,7],
            "ports":[{"pin":{"alias":"en"},"side":"west","offset":10},{"pin":{"label":"Result"},"position":[140,40]}]},
        {"op":"add_component","circuit":1,"kind":"subcircuit","circuit_target_alias":"cell","position":[100,100]},
        {"op":"add_raw_wire","circuit":1,"from":[0,110],"to":[100,110]}
    ]);
    let changes = board.patch(ops, false).unwrap();
    let symbol = &changes["changes"][4];
    assert_eq!(symbol["bounds"], json!([[0, 0], [140, 80]]));
    let snapshot = board.snapshot();
    let cell = &snapshot["circuits"][1];
    assert_eq!(cell["custom_appearance"], true);
    let ports = &cell["interface_ports"];
    assert_eq!(symbol["interface_ports"], *ports);
    assert_eq!(ports[0]["offset"], json!([0, 30]));
    assert_eq!(ports[1]["offset"], json!([0, 10]));
    assert_eq!(ports[2]["offset"], json!([140, 40]));
    board.call("project_save", json!({})).unwrap();
    let bytes = std::fs::read(board.dir.0.join("board.lrs")).unwrap();
    let project = slew_file::parse_native(&bytes).unwrap();
    let art = project.circuits[1].circuit.appearance.as_ref().unwrap();
    assert_eq!(art.shapes.len(), 5);
    assert_eq!(art.shapes[0].paint.fill, Some([1, 2, 3]));
    assert_eq!(art.shapes[0].paint.stroke, Some([5, 6, 7]));
    assert_eq!(slew_file::serialize_native(&project).unwrap(), bytes);
    let reopened = board
        .service
        .call(Request::from_arguments("project_open", json!({"path":"board.lrs"})).unwrap())
        .unwrap();
    board.session = reopened["session_id"].clone();
    let before = board.snapshot();
    assert_eq!(before["circuits"][1]["interface_ports"], *ports);
    assert_eq!(before["circuits"][1]["appearance"], cell["appearance"]);
    let cid = &before["circuits"][1]["id"];
    let wires = &before["circuits"][0]["wires"];
    for bad in [
        json!([{"pin":{"id":1},"position":[10,10]}]),
        json!([{"pin":{"id":1},"side":"west","offset":15}]),
        json!([{"pin":{"id":1},"position":[0,20]},{"pin":{"id":2},"side":"west","offset":20}]),
        json!([{"pin":{"id":1},"side":"south"},{"pin":{"id":1},"side":"north"}]),
        json!([{"pin":{"label":"missing"},"side":"north"}]),
    ] {
        let err = board.patch(json!([{"op":"reset_appearance","circuit":cid},{"op":"set_appearance","circuit":cid,"width":100,"height":60,"require_all_pins":false,"ports":bad}]),false).unwrap_err();
        assert_eq!(err.code, "invalid_edit");
        assert_eq!(err.details["op_index"], 1);
        assert_eq!(before, board.snapshot());
    }
    let restyled = board.patch(json!([{"op":"set_appearance","agent_id":cell["agent_id"],"replace_artwork":true,"require_all_pins":false,"ports":[{"pin":{"agent_id":cell["components"][1]["agent_id"]},"side":"north"}],"title":"","pin_labels":false}]),false).unwrap();
    assert_eq!(
        restyled["changes"][0]["interface_ports"][1]["offset"],
        json!([10, 0])
    );
    let snapshot = board.snapshot();
    let appearance = &snapshot["circuits"][1]["appearance"];
    assert_eq!(restyled["changes"][0]["recipe"]["pin_labels"], false);
    assert_eq!(restyled["changes"][0]["recipe"]["title"], "");
    assert_eq!(appearance["shape_count"], 1);
    assert!(appearance.get("pin_labels").is_none());
    assert!(appearance.get("title").is_none());
    assert_eq!(snapshot["circuits"][0]["wires"], *wires);
    let reset = board
        .patch(json!([{"op":"reset_appearance","id":cid}]), false)
        .unwrap();
    let after = board.snapshot();
    assert_eq!(after["circuits"][1]["custom_appearance"], false);
    assert_eq!(
        reset["changes"][0]["interface_ports"],
        after["circuits"][1]["interface_ports"]
    );
    assert_eq!(after["circuits"][0]["wires"], *wires);
}

#[test]
fn extraction_rejects_invalid_cuts_and_discards_all_changes() {
    let mut board = Board::new();
    let before = board.snapshot();
    let mut setup = vec![
        json!({"op":"add_component","kind":"Pin","circuit":1,"position":[0,0],"alias":"pin"}),
        json!({"op":"add_component","kind":"Constant","circuit":1,"position":[0,0],"alias":"driver"}),
        json!({"op":"add_component","kind":"Constant","circuit":1,"position":[0,100],"properties":{"bits":8},"alias":"wide"}),
        json!({"op":"add_component","kind":"LED","circuit":1,"position":[0,100]}),
        json!({"op":"add_component","kind":"Tunnel","circuit":1,"position":[0,200],"alias":"t","properties":{"label":"shared"}}),
        json!({"op":"add_component","kind":"Tunnel","circuit":1,"position":[0,300],"properties":{"label":"shared"}}),
    ];
    let extract = |name: &str, components: serde_json::Value| json!({"op":"extract_subcircuit","appearance":{"kind":"default"},"name":name,"circuit":1,"components":components});
    for (bad, code) in [
        (extract("Bad", json!([])), "invalid_edit"),
        (extract("Bad", json!([{"alias":"pin"}])), "invalid_edit"),
        (
            extract("Bad", json!([{"alias":"driver"},{"id":2}])),
            "invalid_edit",
        ),
        (extract("Bad", json!([{"alias":"wide"}])), "width_mismatch"),
        (extract("Bad", json!([{"alias":"driver"}])), "invalid_edit"),
        (extract("Bad", json!([{"alias":"t"}])), "invalid_edit"),
        (extract("main", json!([{"id":4},{"id":3}])), "invalid_edit"),
        (
            extract("Bad", json!([{"id":2,"typo":1}])),
            "invalid_arguments",
        ),
        (
            json!({"op":"extract_subcircuit","appearance":{"kind":"default"},"name":"Bad","circuit":1,"components":[{"id":2}],"typo":1}),
            "invalid_arguments",
        ),
        (
            json!({"op":"extract_subcircuit","appearance":{"kind":"default"},"name":"Bad","circuit":1,"components":[{"id":2}],"position":[1,2]}),
            "invalid_edit",
        ),
        (
            json!({"op":"set_appearance","circuit":1,"alias":"pin"}),
            "invalid_arguments",
        ),
        (
            json!({"op":"set_appearance","circuit":1,"width":null}),
            "invalid_arguments",
        ),
        (
            json!({"op":"set_appearance","circuit":1,"width":2010}),
            "invalid_edit",
        ),
        (
            json!({"op":"set_appearance","circuit":1,"ports":[{"pin":{"id":1},"side":"west","position":[0,10]}]}),
            "invalid_edit",
        ),
    ] {
        setup.push(bad.clone());
        let err = board.patch(json!(setup), false).unwrap_err();
        assert_eq!(err.code, code, "{bad} {err:?}");
        assert_eq!(err.details["op_index"], setup.len() - 1);
        assert_eq!(board.snapshot(), before);
        setup.pop();
    }
}

#[test]
fn clock_and_register_keep_internal_routes_and_tick_sequence() {
    let mut board = Board::new();
    let flat = board.patch(json!([
        {"op":"add_component","kind":"Pin","circuit":1,"position":[0,100],"alias":"data","properties":{"label":"D","bits":8}},
        {"op":"add_component","kind":"Pin","circuit":1,"position":[500,100],"alias":"result","properties":{"label":"Q","bits":8,"output":true,"facing":"west"}},
        {"op":"add_component","kind":"Register","circuit":1,"position":[230,100],"alias":"reg","properties":{"bits":8}},
        {"op":"add_component","kind":"Clock","circuit":1,"position":[120,260],"alias":"clk"},
        {"op":"add_component","kind":"Constant","circuit":1,"position":[120,180],"alias":"en","properties":{"value":1}},
        {"op":"add_component","kind":"Constant","circuit":1,"position":[100,0],"alias":"low","properties":{"value":0}},
        {"op":"add_component","kind":"Pull Resistor","circuit":1,"position":[340,20],"alias":"pull","properties":{"pull":"0"}},
        {"op":"connect_ports","circuit":1,"from":{"alias":"data","port":0},"to":{"alias":"reg","port":"d"}},
        {"op":"connect_ports","circuit":1,"from":{"alias":"clk","port":0},"to":{"alias":"reg","port":"clk"}},
        {"op":"connect_ports","circuit":1,"from":{"alias":"en","port":0},"to":{"alias":"reg","port":"en"}},
        {"op":"connect_net","circuit":1,"endpoints":[{"alias":"low","port":0},{"alias":"reg","port":"sel"},{"alias":"reg","port":"pre"},{"alias":"reg","port":"clr"}]},
        {"op":"connect_net","circuit":1,"endpoints":[{"alias":"reg","port":"q"},{"alias":"pull","port":0},{"alias":"result","port":0}]}
    ]),false).unwrap();
    let steps = json!([
        {"set_input":{"target":"D","value":165}},
        {"assert":{"target":"Q","op":"eq","value":0}},
        {"tick":{}},{"assert":{"target":"Q","op":"eq","value":165}},
        {"set_input":{"target":"D","value":90}},
        {"tick":{}},{"assert":{"target":"Q","op":"eq","value":165}},
        {"tick":{}},{"assert":{"target":"Q","op":"eq","value":90}}
    ]);
    for extracted in [false, true] {
        if extracted {
            let components: Vec<_> = flat["changes"].as_array().unwrap()[2..7]
                .iter()
                .map(|item| json!({"id":item["id"]}))
                .collect();
            let result=board.patch(json!([{"op":"extract_subcircuit","appearance":{"kind":"default"},"circuit":1,"components":components,"name":"MemoryCell","position":[220,100]}]),false).unwrap();
            let pins = &result["changes"][0]["boundary_pins"];
            assert_eq!(pins.as_array().unwrap().len(), 2);
            assert_eq!(pins[0]["bits"], 8);
            assert_eq!(pins[1]["bits"], 8);
            assert_eq!(pins[0]["output"], false);
            assert_eq!(pins[1]["output"], true);
            board.call("project_save", json!({})).unwrap();
            let bytes = std::fs::read(board.dir.0.join("board.lrs")).unwrap();
            let project = slew_file::parse_native(&bytes).unwrap();
            for def in &project.circuits {
                assert!(def.circuit.dangling_ends().is_empty());
            }
        }
        let check = board.call("project_check", json!({})).unwrap();
        assert_eq!(
            check["summary"],
            json!({"errors":0,"warnings":0}),
            "{check}"
        );
        let test = board
            .call("simulation_test", json!({"steps":steps}))
            .unwrap();
        assert_eq!(test["assertions_passed"], 4, "{test}");
    }
}

#[test]
fn extracting_one_branch_preserves_the_trunk_and_all_four_states() {
    let mut board = Board::new();
    let setup = json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"properties":{"label":"A","three_state":true}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,100],"properties":{"label":"B","three_state":true}},
        {"op":"add_component","circuit":1,"kind":"Probe","position":[400,0],"properties":{"label":"Trunk","facing":"west"}},
        {"op":"add_component","circuit":1,"kind":"Probe","position":[200,160],"properties":{"label":"Branch","facing":"west"}},
        {"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[400,0]},
        {"op":"add_raw_wire","circuit":1,"from":[0,100],"to":[0,0]},
        {"op":"add_raw_wire","circuit":1,"from":[200,0],"to":[200,160]}
    ]);
    board.patch(setup, false).unwrap();
    let mut steps = Vec::new();
    for (a, b, value) in [
        (None, None, "X"),
        (Some(1), None, "1"),
        (Some(1), Some(0), "E"),
        (Some(0), Some(0), "0"),
    ] {
        for (label, bit) in [("A", a), ("B", b)] {
            steps.push(if let Some(n) = bit {
                json!({"set_input":{"target":label,"value":n}})
            } else {
                json!({"set_input":{"target":label,"unknown":true}})
            });
        }
        steps.push(json!({"assert":{"target":"Trunk","op":"eq","value":value}}));
    }
    for extracted in [false, true] {
        let mut trace = steps.clone();
        let branch = if extracted {
            board.patch(json!([{"op":"extract_subcircuit","appearance":{"kind":"default"},"circuit":1,"name":"Tap","components":[{"id":4}],"position":[260,160]}]),false).unwrap();
            let snapshot = board.snapshot();
            assert!(
                snapshot["circuits"][0]["wires"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|w| w["to"] != json!([200, 160]))
            );
            "Tap/Branch"
        } else {
            "Branch"
        };
        for i in (2..trace.len()).step_by(3).rev() {
            let mut assert = trace[i].clone();
            assert["assert"]["target"] = branch.into();
            trace.insert(i, assert);
        }
        let result = board
            .call("simulation_test", json!({"steps":trace}))
            .unwrap();
        assert_eq!(result["assertions_passed"], 8, "{result}");
    }
}

#[test]
fn splitter_aliases_drive_the_extracted_branch_outputs() {
    let mut board = Board::new();
    let ops = json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"alias":"in","properties":{"bits":2,"label":"Data"}},
        {"op":"add_component","circuit":1,"kind":"Splitter","position":[200,0],"alias":"split","properties":{"input_bits":2,"fanout":2,"mapping":[0,1]}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[400,-60],"alias":"first","properties":{"output":true,"label":"Lo","facing":"west"}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[400,60],"alias":"second","properties":{"output":true,"label":"Hi","facing":"west"}},
        {"op":"connect_ports","circuit":1,"from":{"alias":"in","port":0},"to":{"alias":"split","port":0}},
        {"op":"connect_ports","circuit":1,"from":{"alias":"split","port":1},"to":{"alias":"first","port":0}},
        {"op":"connect_ports","circuit":1,"from":{"alias":"split","port":2},"to":{"alias":"second","port":0}},
        {"op":"extract_subcircuit","appearance":{"kind":"default"},"circuit":1,"name":"Bus","components":[{"alias":"split"}],"alias":"bus"},
        {"op":"add_component","circuit":1,"kind":"subcircuit","position":[600,0],"circuit_target_alias":"bus"}
    ]);
    let plan = board
        .call(
            "project_plan",
            json!({"prefix_ops":&ops.as_array().unwrap()[..7],"op":ops[7]}),
        )
        .unwrap();
    let cut = &plan["proposal"]["boundaries"];
    for (index, bit) in [(1, 0), (2, 1)] {
        assert_eq!(cut[index]["output"], true);
        let driver = &cut[index]["drivers"][0];
        assert_eq!(driver["id"], 1);
        assert_eq!(driver["bit"], 0);
        assert_eq!(driver["source_bit"], bit);
        assert_eq!(driver["via_splitter"], true);
    }
    let result = board.patch(ops, false).unwrap();
    assert_eq!(result["changes"][7]["boundary_pins"][0]["bits"], 2);
    let test = board
        .call(
            "simulation_test",
            json!({"steps":[
                {"set_input":{"target":"Data","value":2}},
                {"assert":{"target":"Lo","op":"eq","value":0}},
                {"assert":{"target":"Hi","op":"eq","value":1}}
            ]}),
        )
        .unwrap();
    assert_eq!(test["assertions_passed"], 2, "{test}");
}

#[test]
fn blocked_parent_route_can_use_tunnels_without_leaking_the_failed_cut() {
    let mut board = Board::new();
    let mut setup = vec![
        json!({"op":"add_circuit","name":"Sheet","alias":"sheet"}),
        json!({"op":"add_component","circuit_alias":"sheet","kind":"Pin","alias":"src","position":[0,0],"properties":{"bits":8}}),
        json!({"op":"add_component","circuit_alias":"sheet","kind":"Probe","alias":"probe","position":[100,0],"properties":{"facing":"west"}}),
        json!({"op":"connect_ports","circuit_alias":"sheet","from":{"alias":"src","port":0},"to":{"alias":"probe","port":0}}),
    ];
    for y in (-280..=280).step_by(70) {
        setup.push(
            json!({"op":"add_component","kind":"ROM","circuit_alias":"sheet","position":[300,y]}),
        );
    }
    setup.push(json!({"op":"extract_subcircuit","appearance":{"kind":"default"},"circuit_alias":"sheet","name":"Check","position":[400,0],"components":[{"alias":"probe"}]}));
    let before = board.snapshot();
    let err = board.patch(json!(setup), false).unwrap_err();
    assert_eq!(err.code, "route_blocked", "{err:?}");
    assert_eq!(err.details["op_index"], setup.len() - 1);
    assert_eq!(board.snapshot(), before);
    setup.last_mut().unwrap()["policy"] = json!({"tunnel_policy":"blocked"});
    let result = board.patch(json!(setup), false).unwrap();
    let change = &result["changes"][setup.len() - 1];
    let tunnels = change["tunnels"].as_array().unwrap();
    assert_eq!(tunnels.len(), 2);
    assert_eq!(tunnels[0]["label"], tunnels[1]["label"]);
    for tunnel in tunnels {
        assert_eq!(tunnel["circuit"], change["circuit"]);
        assert_eq!(tunnel["bits"], 8);
    }
}

#[test]
fn cut_is_reviewable_before_blocked_guides_and_partition_replays_explicit_slots() {
    let mut b = Board::new();
    let prefix = json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"alias":"src"},
        {"op":"add_component","circuit":1,"kind":"NOT Gate","position":[200,0],"alias":"gate"},
        {"op":"connect_ports","circuit":1,"from":{"alias":"src","port":0},"to":{"alias":"gate","port":"in0"}}
    ]);
    let initial = b.snapshot();
    let mut group = json!({"name":"Sub","components":[{"alias":"gate"}],"position":[120,-20],
        "appearance":{"width":80,"height":80},"boundaries":[{"endpoint":{"alias":"src","port":0},
        "label":"I","symbol_at":[0,20],"outside_guide":{"waypoints":[[160,10]]}}]});
    let partition = |g: &serde_json::Value| json!({"op":"auto_partition","circuit":1,"groups":[g]});
    let preview = b
        .call(
            "project_plan",
            json!({"prefix_ops":prefix,"op":partition(&group)}),
        )
        .unwrap();
    let proposal = &preview["proposal"]["extracted"][0];
    assert_eq!(proposal["budget"]["components"], 2);
    assert_eq!(proposal["boundaries"][0]["symbol_at"], json!([0, 20]));
    let submit = |g: &serde_json::Value| {
        let mut ops = prefix.clone();
        ops.as_array_mut().unwrap().push(partition(g));
        ops
    };
    let err = b.patch(submit(&group), false).unwrap_err();
    assert_eq!(err.code, "route_blocked");
    assert_eq!(
        err.details["field_path"],
        "groups[0].boundaries[0].outside_guide.waypoints[0]"
    );
    assert_eq!(err.details["side"], "outside");
    for k in ["group_index", "boundary_index", "net_index"] {
        assert_eq!(err.details[k], 0);
    }
    let mut off_grid = group.clone();
    off_grid["boundaries"][0]["symbol_at"] = json!([0, 15]);
    let invalid = b.patch(submit(&off_grid), false).unwrap_err();
    assert_eq!(
        invalid.details["field_path"],
        "groups[0].boundaries[0].symbol_at"
    );
    assert_eq!(invalid.details["boundary_index"], 0);
    assert_eq!(invalid.details["group_index"], 0);
    let mut collision = group.clone();
    collision["position"] = json!([0, -20]);
    let blocked = b.patch(submit(&collision), false).unwrap_err();
    assert_eq!(blocked.code, "placement_blocked", "{blocked:?}");
    assert_eq!(blocked.details["field_path"], "groups[0].position");
    assert_eq!(blocked.details["candidate_count"], 1);
    assert_eq!(blocked.details["windows"], json!([]));
    assert_eq!(blocked.details["blockers"][0]["component_id"], 1);
    assert_eq!(b.snapshot(), initial);
    group["boundaries"][0]["outside_guide"] = json!({"waypoints":[[50,0]]});
    let replay = b.patch(submit(&group), false).unwrap();
    let actual = &replay["changes"][3]["extracted"][0];
    assert_eq!(actual["slots"], proposal["slots"]);
    assert_eq!(actual["generated_components"], 1);
}

#[test]
fn grouped_boundary_selectors_resolve_before_the_first_group_moves() {
    let mut board = Board::new();
    let prefix = json!([
        {"op":"add_component","circuit":1,"kind":"NOT Gate","position":[100,0],"alias":"a"},
        {"op":"add_component","circuit":1,"kind":"NOT Gate","position":[400,0],"alias":"b"},
        {"op":"connect_ports","circuit":1,"from":{"alias":"a","port":"out"},"to":{"alias":"b","port":"in0"}}
    ]);
    let cut = json!({"op":"auto_partition","circuit":1,"groups":[
        {"name":"Source","appearance":{},"components":[{"alias":"a"}],"position":[0,-20],
         "boundaries":[{"endpoint":{"alias":"b","port":"in0"},"label":"Q","symbol_at":[120,20]}]},
        {"name":"Sink","appearance":{},"components":[{"alias":"b"}],"position":[300,-20],
         "boundaries":[{"endpoint":{"alias":"a","port":"out"},"label":"D","symbol_at":[0,20]}]}
    ]});
    let plan = board
        .call("project_plan", json!({"prefix_ops":prefix,"op":cut}))
        .unwrap();
    let mut ops = prefix;
    ops.as_array_mut().unwrap().push(cut);
    let actual = board.patch(ops, false).unwrap();
    for i in 0..2 {
        let child = &plan["proposal"]["extracted"][i];
        assert_eq!(child["boundaries"][0]["output"], i == 0);
        assert_eq!(
            actual["changes"][3]["extracted"][i]["slots"],
            child["slots"]
        );
    }
}
