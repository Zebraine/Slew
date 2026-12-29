use super::{Board, Value, json};

fn chain(count: usize, policy: Value) -> Vec<Value> {
    let mut ops = vec![
        json!({"op":"add_component","circuit":1,"kind":"Pin","alias":"a","position":[0,0],"properties":{"label":"A"}}),
        json!({"op":"add_component","circuit":1,"kind":"Pin","alias":"b","position":[count*200+2000,0],"properties":{"output":true,"facing":"west","label":"B"}}),
        json!({"op":"add_component","circuit":1,"kind":"Probe","position":[count*200+2000,200],"properties":{"facing":"west","label":"Watch"}}),
    ];
    let mut nets = Vec::new();
    let mut source = json!({"label":"A","port":"io"});
    for i in 1..=count {
        let alias = format!("g{i}");
        ops.push(json!({"op":"add_component","circuit":1,"kind":"NOT Gate","position":[i*200,0],"alias":alias}));
        nets.push(json!({"endpoints":[source,{"alias":alias,"port":"in0"}]}));
        source = json!({"alias":alias,"port":"out"});
    }
    nets.push(json!({"endpoints":[source,{"alias":"b","port":0},{"id":3,"port":"in"}]}));
    if policy["tunnel_policy"]
        .as_str()
        .is_some_and(|v| v != "never")
    {
        nets.last_mut().unwrap()["name"] = "result".into();
    }
    ops.push(json!({"op":"route_nets","circuit":1,"policy":policy,"nets":nets}));
    ops
}

fn verify(board: &mut Board) {
    let check = board.call("project_check", json!({})).unwrap();
    assert_eq!(check["summary"]["errors"], 0, "{check}");
    let proof = board
        .call("circuit_equivalence", json!({"other_path":"board.lrs"}))
        .unwrap();
    assert_eq!(proof["proof"], "exhaustive", "{proof}");
    assert_eq!(proof["equivalent"], true, "{proof}");
}

#[test]
fn hybrid_policies_preserve_all_outputs() {
    for policy in ["never", "global_only", "congested", "auto"] {
        let mut board = Board::new();
        let mut ops = chain(
            2,
            match policy {
                "never" => json!({}),
                "global_only" => json!({"tunnel_policy":policy,"max_fanout_direct":3}),
                _ => json!({"tunnel_policy":policy,"max_fanout_direct":3,"max_wire_span":800}),
            },
        );
        let mut baseline = chain(2, json!({}));
        baseline.last_mut().unwrap()["policy"] = json!({});
        board.patch(json!(baseline), false).unwrap();
        board.call("project_save", json!({})).unwrap();
        // Compare to an independently wired, saved flat project.
        board.session = board
            .service
            .call(
                super::Request::from_arguments("project_create", json!({"path":"routed.lrs"}))
                    .unwrap(),
            )
            .unwrap()["session_id"]
            .clone();
        let before = board.snapshot();
        let mut bad = ops.clone();
        bad.last_mut().unwrap()["nets"][1]["endpoints"][0]["port"] = "missing".into();
        assert!(board.patch(json!(bad), false).is_err());
        assert_eq!(before, board.snapshot());
        ops.push(json!({"op":"route_nets","circuit":1,"nets":[{"endpoints":[{"alias":"a","port":0},{"alias":"g1","port":"in0"}]}]}));
        let reply = board.patch(json!(ops), false).unwrap();
        let change = &reply["changes"][5];
        let expected = usize::from(policy != "never");
        assert_eq!(change["summary"]["routed_tunnel"], expected, "{change}");
        assert_eq!(change["summary"]["routed_wire"], 3 - expected);
        assert_eq!(change["summary"]["total_tunnels_added"], 3 * expected);
        if expected > 0 {
            assert_eq!(change["nets"][2]["tunnel_label"], "result");
        }
        assert_eq!(reply["changes"][6]["summary"]["already_connected"], 1);
        verify(&mut board);
    }
}

#[test]
fn grouped_and_automatic_partitions_preserve_the_root_and_truth_table() {
    for automatic in [false, true] {
        let mut board = Board::new();
        let count = if automatic { 18 } else { 4 };
        board.patch(json!(chain(count, json!({}))), false).unwrap();
        board.call("project_save", json!({})).unwrap();
        let before = board.snapshot();
        let mut partition = json!({"op":"auto_partition","circuit":1,
            "policy":{"subcircuits":{"max_components_per_sheet":16,"max_external_ports":2},
                "routing":if automatic {json!({})}else{json!({"tunnel_policy":"auto","max_wire_span":800})}}});
        if automatic {
            partition["name_prefix"] = "Stage".into();
            partition["appearance"] = json!({});
            let mut plan = board.call("project_plan", json!({"op":partition})).unwrap();
            let attempt = &plan["proposal"]["inference"]["attempts"][0];
            assert_eq!(attempt["selected"], 14);
            assert_eq!(
                attempt["candidates"][14]["failed_budgets"],
                json!(["max_components_per_sheet"])
            );
            partition = plan["resolved_op"].take();
        } else {
            partition["groups"] = json!([
                {"name":"Stage_1","appearance":{},"alias":"first","instance_alias":"front","components":[{"id":4},{"agent_id":before["circuits"][0]["components"][4]["agent_id"]}]},
                {"name":"Stage_2","appearance":{},"components":[{"id":6},{"id":7}]}
            ]);
            for bad in [
                json!({"op":"auto_partition","circuit":1}),
                json!({"op":"auto_partition","circuit":1,"groups":[{"name":"One","appearance":{},"components":[{"id":4}]},{"name":"Two","appearance":{},"components":[{"id":4}]}]}),
                json!({"op":"auto_partition","circuit":1,"groups":[{"name":"One","appearance":{},"components":[{"id":4}]},{"name":"One","appearance":{},"components":[{"id":6}]}]}),
            ] {
                assert!(board.patch(json!([bad]), false).is_err());
                assert_eq!(before, board.snapshot());
            }
        }
        let ops = json!([partition]);
        let preview = board.patch(ops.clone(), true).unwrap();
        assert_eq!(before, board.snapshot());
        let result = board.patch(ops, false).unwrap();
        assert_eq!(preview["changes"], result["changes"]);
        let change = &result["changes"][0];
        let extracted = change["extracted"].as_array().unwrap();
        assert_eq!(extracted.len(), 2, "{change}");
        assert_eq!(extracted[0]["name"], "Stage_1");
        assert_eq!(change["before"]["components"], count + 3);
        assert_eq!(
            change["after"]["tunnels"].as_u64().unwrap() > 0,
            !automatic,
            "{change}"
        );
        let after = board.snapshot();
        for i in 0..3 {
            assert_eq!(
                before["circuits"][0]["components"][i]["agent_id"],
                after["circuits"][0]["components"][i]["agent_id"]
            );
        }
        for (i, item) in extracted.iter().enumerate() {
            assert_eq!(item["port_count"], 2);
            let moved = item["moved_components"].as_array().unwrap();
            assert_eq!(item["component_count"], moved.len());
            for mapping in moved {
                assert!(
                    before["circuits"][0]["components"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|c| c["id"] == mapping["source_id"])
                );
                assert!(
                    after["circuits"][i + 1]["components"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|c| c["id"] == mapping["id"] && c["agent_id"] == mapping["agent_id"])
                );
            }
            assert_eq!(after["circuits"][i + 1]["custom_appearance"], true);
            assert!(
                after["circuits"][i + 1]["components"]
                    .as_array()
                    .unwrap()
                    .len()
                    <= 16
            );
        }
        verify(&mut board);
    }
}

#[test]
fn batch_operations_require_named_fields_and_validate_policy_bounds() {
    let mut board = Board::new();
    for op in [
        json!({"op":"route_nets","circuit":1,"nets":[],"policy":[]}),
        json!({"op":"route_nets","circuit":1,"nets":[[[]]]}),
        json!({"op":"route_nets","circuit":1,"nets":[],"policy":{"congestion_passes":17}}),
        json!({"op":"auto_partition","circuit":1,"groups":[["Cell",[{"id":1}]]]}),
        json!({"op":"auto_partition","circuit":1,"policy":{"routing":[]}}),
        json!({"op":"auto_partition","circuit":1,"policy":{"subcircuits":{"max_external_ports":1}}}),
    ] {
        let error = board.patch(json!([op]), false).unwrap_err();
        assert_eq!(error.code, "invalid_arguments", "{op}");
        assert_eq!(error.details["op_index"], 0);
    }
}

#[test]
fn layout_resolves_aliases_and_rolls_back_on_invalid_endpoints_or_geometry() {
    let mut board = Board::new();
    let mut ops = json!([
        {"op":"add_circuit","name":"Stage","alias":"unit"},
        {"op":"add_component","kind":"Pin","position":[0,0],"circuit_alias":"unit","alias":"x"},
        {"op":"add_component","kind":"LED","position":[0,0],"circuit_alias":"unit","alias":"y"},
        {"op":"add_raw_wire","from":[0,0],"to":[100,0],"circuit_alias":"unit"},
        {"op":"layout_circuit","circuit_alias":"unit","nets":[[{"alias":"x","port":"io"},{"alias":"y","port":0}]],"wire_action":"clear","pinned":[{"alias":"x"}]}
    ]);
    let before = board.snapshot();
    let preview = board.patch(ops.clone(), true).unwrap();
    assert_eq!(preview["changes"][4]["cleared_wires"], 1);
    assert_eq!(preview["changes"][3]["wire_ids"], json!([]));
    assert_eq!(preview["changes"][4]["moved_components"], 1);
    for field in [
        json!({"row_gap":13}),
        json!({"origin":[100,11]}),
        json!({"pinned":[{"alias":"x"},{"alias":"y"}]}),
        json!({"nets":[[{"alias":"x","port":7},{"alias":"y","port":0}]]}),
    ] {
        let mut bad = ops.clone();
        bad[4]
            .as_object_mut()
            .unwrap()
            .extend(field.as_object().unwrap().clone());
        assert_eq!(board.patch(bad, false).unwrap_err().details["op_index"], 4);
        assert_eq!(board.snapshot(), before);
    }
    ops[4]["row_gap"] = json!(60);
    board.patch(ops, false).unwrap();
    let saved = board.snapshot();
    let child = &saved["circuits"][1];
    assert_eq!(child["components"][0]["position"], json!([0, 0]));
    assert_eq!(child["wires"], json!([]));
}

#[test]
fn explicit_layout_wire_actions_are_atomic() {
    let mut b = Board::new();
    b.patch(
        json!([
            {"op":"add_component","kind":"Pin","position":[0,0],"circuit":1},
            {"op":"add_component","kind":"Pin","position":[200,0],"circuit":1},
            {"op":"add_raw_wire","from":[0,0],"to":[200,0],"circuit":1}
        ]),
        false,
    )
    .unwrap();
    let before = b.snapshot();
    let layout = json!({"op":"layout_circuit","owner_agent_id":before["circuits"][0]["agent_id"]});
    let error = b.patch(json!([layout]), false).unwrap_err();
    assert_eq!(error.details["wire_count"], 1);
    assert_eq!(error.details["field_path"], "wire_action");
    let mut op = layout;
    op["wire_action"] = "keep_coordinates".into();
    assert_eq!(error.details["circuit"], 1);
    assert_eq!(b.snapshot(), before);
    b.patch(json!([op]), false).unwrap();
    let after = b.snapshot();
    assert_ne!(
        after["circuits"][0]["components"],
        before["circuits"][0]["components"]
    );
    assert_eq!(
        after["circuits"][0]["wires"],
        before["circuits"][0]["wires"]
    );
    op["wire_action"] = "clear".into();
    assert_eq!(
        b.patch(json!([op]), false).unwrap()["changes"][0]["cleared_wires"],
        1
    );
    assert_eq!(b.snapshot()["circuits"][0]["wires"], json!([]));
}

#[test]
fn strict_routing_rejects_conflicts_and_ignores_empty_auto_guides() {
    let mut b = Board::new();
    let ops = chain(1, json!({}));
    b.patch(json!(&ops[..4]), false).unwrap();
    let endpoints = json!([{"id":1,"port":0},{"id":2,"port":0}]);
    let mut op = json!({"op":"connect_net","circuit":1,"endpoints":endpoints,"policy":{"tunnel_policy":"explicit"},"style":"tunnel","name":"Bus"});
    assert_eq!(
        b.patch(json!([op]), true).unwrap()["changes"][0]["tunnels"][0]["label"],
        "Bus"
    );
    for (field, v) in [
        ("trunk", json!({"x":60})),
        ("waypoints", json!([[20, 10]])),
        ("corner", json!("hv")),
        ("route_mode", json!("direct")),
    ] {
        let mut bad = op.clone();
        bad[field] = v;
        assert_eq!(
            b.patch(json!([bad]), true).unwrap_err().details["field_path"],
            field
        );
    }
    op["style"] = "wire".into();
    assert_eq!(
        b.patch(json!([op]), true).unwrap_err().details["field_path"],
        "name"
    );
    op["fallback"] = "tunnel".into();
    assert_eq!(
        b.patch(json!([op]), true).unwrap_err().details["field_path"],
        "ops[0].fallback"
    );
    let mut batch = json!({"op":"route_nets","circuit":1,"policy":{},"nets":[{"endpoints":[{"id":1,"port":0},{"id":2,"port":0},{"id":3,"port":0}],"corner":"auto","waypoints":[]}]});
    assert_eq!(
        b.patch(json!([batch]), true).unwrap()["changes"][0]["nets"][0]["mode"],
        "wire"
    );
    let mut contradictory = batch.clone();
    contradictory["policy"]["preset"] = "zero_tunnel".into();
    contradictory["policy"]["tunnel_policy"] = "auto".into();
    let error = b.patch(json!([contradictory]), true).unwrap_err();
    assert_eq!(error.details["field_path"], "policy.tunnel_policy");
    assert_eq!(error.details["phase"], "route");
    batch["nets"][0]["style"] = "tunnel".into();
    assert_eq!(
        b.patch(json!([batch]), true).unwrap_err().details["field_path"],
        "policy.tunnel_policy"
    );
}

#[test]
fn final_caps_hold_across_operations_and_invalid_choices_are_atomic() {
    let mut b = Board::new();
    let before = b.snapshot();
    let base = json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,100]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[200,100],"properties":{"output":true,"facing":"west"}},
        {"op":"route_nets","circuit":1,"order":"request","explain":true,"nets":[
            {"endpoints":[{"id":1,"port":0},{"id":2,"port":0}],"hard_limits":{"max_crossings":0}}]},
        {"op":"add_wire","circuit":1,"from":[100,0],"to":[100,200]}
    ]);
    let err = b.patch(base.clone(), false).unwrap_err();
    assert!(err.details.get("op_index").is_none());
    assert_eq!(err.details["constraint_op_index"], 2);
    assert_eq!(err.details["op_indices"], json!([2, 3]));
    assert_eq!(err.details["attribution"], "joint");
    assert_eq!(err.details["net_index"], 0);
    assert_eq!(err.details["actual"], 1);
    assert_eq!(
        err.details["crossing_points"][0]["point"],
        json!([100, 100])
    );
    for (key, val) in [
        ("root", json!({"id":1,"port":1})),
        (
            "taps",
            json!([{"endpoint":{"id":2,"port":0},"at":[105,100]}]),
        ),
    ] {
        let mut ops = base.clone();
        ops[2]["nets"][0][key] = val;
        let err = b.patch(ops, false).unwrap_err();
        assert_eq!(err.details["net_index"], 0);
        assert!(err.details["field_path"].as_str().unwrap().contains(key));
    }
    let mut ops = base;
    ops[2]["nets"][0]["taps"] = json!([{"endpoint":{"id":2,"port":0},"at":[100,100]}]);
    ops[2]["nets"][0]["waypoints"] = json!([[60, 100]]);
    assert!(
        b.patch(ops, false).unwrap_err().details["field_path"]
            .as_str()
            .unwrap()
            .contains("taps")
    );
    assert_eq!(before, b.snapshot());
}

#[test]
fn exact_tunnel_name_collision_cannot_be_suffixed() {
    let mut b = Board::new();
    let before = b.snapshot();
    let ops = json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,100]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[500,100],"properties":{"output":true,"facing":"west"}},
        {"op":"add_component","circuit":1,"kind":"Tunnel","position":[0,300],"properties":{"label":"BUS"}},
        {"op":"route_nets","circuit":1,"policy":{"tunnel_policy":"auto"},"nets":[
            {"style":"tunnel","name":"BUS","name_mode":"exact","endpoints":[{"id":1,"port":0},{"id":2,"port":0}]}]}
    ]);
    let e = b.patch(ops, false).unwrap_err();
    assert_eq!(e.details["field_path"], "nets[0].name", "{e:?}");
    assert_eq!(b.snapshot(), before);
}

#[test]
fn a_later_guided_net_can_exceed_an_earlier_final_crossing_limit() {
    let mut board = Board::new();
    let before = board.snapshot();
    let ops = json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,100]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[200,100],"properties":{"output":true,"facing":"west"}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[100,0],"properties":{"facing":"south"}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[100,200],"properties":{"output":true,"facing":"north"}},
        {"op":"route_nets","circuit":1,"order":"request","explain":true,"nets":[
            {"endpoints":[{"id":1,"port":0},{"id":2,"port":0}],"allow_reverse":false,"hard_limits":{"max_crossings":0}},
            {"endpoints":[{"id":3,"port":0},{"id":4,"port":0}],"route_mode":"direct"}]}
    ]);
    let e = board.patch(ops, false).unwrap_err();
    assert_eq!(
        e.details["field_path"], "nets[0].hard_limits.max_crossings",
        "{e:?}"
    );
    assert_eq!(e.details["net_index"], 0);
    assert_eq!(e.details["trial_index"], 0);
    assert_eq!(e.details["actual"], 1);
    assert_eq!(board.snapshot(), before);
}

#[test]
fn w2_mixed_keep_preserves_crossing_interiors_and_journals_every_selector() {
    let mut b = Board::new();
    b.patch(
        json!([
            {"op":"add_wire","circuit":1,"from":[0,60],"to":[200,60]},
            {"op":"add_raw_wire","circuit":1,"from":[80,0],"to":[80,120]}
        ]),
        false,
    )
    .unwrap();
    let old = b.snapshot();
    let prefix = json!([
        {"op":"add_component","kind":"Pin","position":[120,60],"alias":"a","circuit":1},
        {"op":"add_component","kind":"NOT Gate","position":[500,0],"alias":"gate","circuit":1},
        {"op":"add_component","kind":"LED","position":[800,40],"alias":"y","circuit":1}
    ]);
    let op = json!({"op":"layout_circuit","circuit":1,"wire_action":"keep_coordinates",
        "pinned":[{"alias":"y"}],"lock_y":[{"alias":"a"}],"lock_x":[{"alias":"gate"}],
        "keep_facing":[{"alias":"gate"}],"partial_columns":[{"index":3,"members":[{"alias":"gate"}]}],
        "nets":[[{"alias":"a","port":0},{"alias":"gate","port":1}]]});
    let plan = b
        .call("project_plan", json!({"prefix_ops":prefix,"op":op}))
        .unwrap();
    let mut ops = prefix;
    ops.as_array_mut().unwrap().push(op);
    let preview = b.patch(ops.clone(), true).unwrap();
    assert_eq!(old, b.snapshot());
    let replay = b.patch(ops, false).unwrap();
    assert_eq!(preview["changes"], replay["changes"]);
    assert_eq!(preview["identity"], replay["identity"]);
    let layout = &replay["changes"][3];
    assert_eq!(plan["proposal"], *layout);
    assert_eq!(layout["connectivity"], "explicit");
    assert_eq!(layout["empty_levels"], json!([1, 2]));
    assert_eq!(layout["placements"][1]["column"], 3);
    assert_eq!(layout["placements"][1]["inferred_column"], 1);
    assert_eq!(layout["placements"][2]["row"], Value::Null);
    assert_eq!(layout["placements"][2]["column"], Value::Null);
    assert_eq!(
        layout["contact_changes"],
        json!([
            {"position":[80,60],"wires":[1,2],"before":[],"after":[[3,0]]},
            {"position":[120,60],"wires":[1],"before":[[3,0]],"after":[]}
        ])
    );
    assert!(layout["wire_warning"].as_str().unwrap().contains("detach"));
    assert_eq!(
        b.snapshot()["circuits"][0]["wires"],
        old["circuits"][0]["wires"]
    );
    let effects = replay["identity"]["operations"].as_array().unwrap();
    for (field, role) in [
        ("pinned[0]", "constraint"),
        ("lock_y[0]", "constraint"),
        ("lock_x[0]", "constraint"),
        ("keep_facing[0]", "constraint"),
        ("partial_columns[0].members[0]", "constraint"),
        ("nets[0][0]", "read"),
        ("nets[0][1]", "read"),
        ("placements[0]", "write"),
        ("placements[1]", "write"),
    ] {
        assert!(
            effects
                .iter()
                .any(|e| e["op_index"] == 3 && e["role"] == role && e["field_path"] == field),
            "{field}: {effects:?}"
        );
    }
}

#[test]
fn w2_invalid_constraints_report_the_failing_field_without_commit() {
    let mut b = Board::new();
    b.patch(
        json!([
            {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]},
            {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]}
        ]),
        false,
    )
    .unwrap();
    let old = b.snapshot();
    for (mut op, path) in [
        (json!({"pinned":[{"id":1},{"id":2}]}), "pinned[1]"),
        (
            json!({"pinned":[{"id":1}],"lock_x":[{"id":1}]}),
            "lock_x[0]",
        ),
        (json!({"lock_y":[{"id":1},{"id":1}]}), "lock_y[1]"),
        (json!({"pinned":[{"alias":"bad"}]}), "pinned[0]"),
        (json!({"keep_facing":[{"id":9}]}), "keep_facing[0]"),
        (
            json!({"columns":[[{"id":1},{"id":2}]],"row_gap":0}),
            "row_gap",
        ),
        (
            json!({"columns":[[{"id":1},{"id":2}]],"lock_y":[{"id":1},{"id":2}]}),
            "lock_y[1]",
        ),
        (
            json!({"columns":[],"partial_columns":[]}),
            "partial_columns",
        ),
        (
            json!({"partial_columns":[{"index":4096,"members":[{"id":1}]}]}),
            "partial_columns[0].index",
        ),
        (
            json!({"partial_columns":[{"index":0,"members":[{"id":1}]},{"index":0,"members":[{"id":2}]}]}),
            "partial_columns[1].index",
        ),
        (
            json!({"partial_columns":[{"index":0,"members":[{"id":1},{"id":1}]}]}),
            "partial_columns[0].members[1]",
        ),
        (
            json!({"pinned":[{"id":1}],"partial_columns":[{"index":1,"members":[{"id":1}]}]}),
            "partial_columns[0].members[0]",
        ),
        (
            json!({"partial_columns":[{"index":0,"members":[{"id":99}]}]}),
            "partial_columns[0].members[0]",
        ),
        (json!({"origin":[0,1000010]}), "origin[1]"),
        (
            json!({"single_fanout":{"mode":"nearby","distance":15}}),
            "single_fanout.distance",
        ),
        (
            json!({"single_fanout":{"mode":"nearby","offsets":[0,7]}}),
            "single_fanout.offsets[1]",
        ),
        (
            json!({"nets":[[{"id":1,"port":0},{"id":2,"port":9}]]}),
            "nets[0][1]",
        ),
        (json!({"connectivity":"explicit"}), "nets"),
        (json!({"connectivity":"physical","nets":[]}), "nets"),
        (json!({"connectivity":"none","nets":[]}), "nets"),
        (json!({"connectivity":"contacts_only","nets":[]}), "nets"),
    ] {
        op["op"] = "layout_circuit".into();
        op["circuit"] = 1.into();
        let e = b.patch(json!([op]), false).unwrap_err();
        assert_eq!(e.details["field_path"], path, "{op} {e:?}");
        if path == "pinned[1]" {
            assert_eq!(e.details["axes"], json!(["x", "y"]));
            assert_eq!(e.details["component_ids"], json!([2, 1]));
            assert_eq!(e.details["bounds"].as_array().unwrap().len(), 2);
            assert!(e.details["layout_search"]["probe_limit"].is_number());
        }
    }
    assert_eq!(old, b.snapshot());
}

#[test]
fn w2_clear_distinguishes_supplied_empty_nets_and_preserves_prefix_contacts() {
    let mut b = Board::new();
    let prefix = json!([
        {"op":"add_component","circuit":1,"kind":"NOT Gate","position":[0,0]},
        {"op":"add_component","circuit":1,"kind":"NOT Gate","position":[200,0]},
        {"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[190,0]}
    ]);
    for (mut op, source, levels) in [
        (json!({}), "physical", json!([[], [1], [2], []])),
        (
            json!({"connectivity":"contacts_only"}),
            "contacts_only",
            json!([[], [1, 2], []]),
        ),
        (
            json!({"connectivity":"none"}),
            "none",
            json!([[], [1, 2], []]),
        ),
        (json!({"nets":[]}), "explicit", json!([[], [1, 2], []])),
    ] {
        op["op"] = "layout_circuit".into();
        op["circuit"] = 1.into();
        op["wire_action"] = "clear".into();
        let plan = b
            .call("project_plan", json!({"prefix_ops":prefix,"op":op}))
            .unwrap();
        let change = &plan["proposal"];
        assert_eq!(change["cleared_wires"], 1);
        assert_eq!(change["connectivity"], source);
        assert_eq!(change["ordered_columns"], levels);
    }
}

#[test]
fn w2_layout_decode_errors_keep_nested_paths_and_operation_indices() {
    let mut b = Board::new();
    for (mut op, path) in [
        (json!({"partial_columns":[[1,[]]]}), "partial_columns[0]"),
        (
            json!({"partial_columns":[{"index":-1,"members":[]}]}),
            "partial_columns[0].index",
        ),
        (
            json!({"partial_columns":[{"index":1,"members":[{"id":2,"alias":"dup"}]}]}),
            "partial_columns[0].members[0]",
        ),
        (json!({"lock_x":[{"label":"unscoped"}]}), "lock_x[0]"),
        (json!({"lock_y":[null]}), "lock_y[0]"),
        (json!({"wire_action":"keep"}), "wire_action"),
        (json!({"connectivity":"auto"}), "connectivity"),
        (
            json!({"single_fanout":{"mode":"invalid"}}),
            "single_fanout.mode",
        ),
        (json!({"text":"top"}), "text"),
    ] {
        op["op"] = "layout_circuit".into();
        op["circuit"] = 1.into();
        let e = b
            .patch(json!([{"op":"add_circuit","name":"prefix"},op]), false)
            .unwrap_err();
        assert_eq!(e.code, "invalid_arguments");
        assert_eq!(e.details["op_index"], 1);
        assert_eq!(e.details["field_path"], format!("ops[1].{path}"));
    }
}
