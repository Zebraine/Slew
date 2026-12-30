use super::{Board, Value, json};

fn inverter() -> (Board, Value) {
    let mut b = Board::new();
    let result = b.call("project_patch",json!({"inspect":["final"],"ops":[
        {"op":"add_component","circuit":1,"alias":"a","kind":"Pin","position":[0,0],"properties":{"label":"A"}},
        {"op":"add_component","circuit":1,"alias":"gate","kind":"NOT Gate","position":[200,0]},
        {"op":"add_component","circuit":1,"alias":"y","kind":"Pin","position":[400,0],"properties":{"label":"Y","output":true,"facing":"west"}},
        {"op":"add_component","circuit":1,"alias":"b","kind":"Pin","position":[0,100],"properties":{"label":"B"}},
        {"op":"add_component","circuit":1,"alias":"z","kind":"Pin","position":[400,100],"properties":{"label":"Z","output":true,"facing":"west"}},
        {"op":"route_nets","circuit":1,"nets":[
            {"endpoints":[{"alias":"a","port":0},{"alias":"gate","port":"in0"}]},
            {"endpoints":[{"alias":"gate","port":"out"},{"alias":"y","port":0}]},
            {"endpoints":[{"alias":"b","port":0},{"alias":"z","port":0}]}
        ]}
    ]})).unwrap();
    (b, result["final"][0].clone())
}

fn plan_and_commit(b: &mut Board, op: Value) -> Value {
    let before = b.snapshot();
    let inspect = json!(["diff", "check", "metrics"]);
    let plan = b
        .call("project_plan", json!({"op":op,"inspect":inspect}))
        .unwrap();
    let args = json!({"inspect":inspect,"guard":{"revision":plan["base_revision"]},"ops":[plan["resolved_op"]]});
    let mut dry = args.clone();
    dry["dry_run"] = true.into();
    let preview = b.call("project_patch", dry).unwrap();
    assert_eq!(b.snapshot(), before);
    let result = b.call("project_patch", args).unwrap();
    assert_eq!(result["changes"][0], plan["proposal"]);
    assert_eq!(result["changes"], preview["changes"]);
    assert_eq!(result["identity"], preview["identity"]);
    for field in ["diff", "check", "metrics", "final"] {
        assert!(plan[field].is_object() || plan[field].is_array());
        assert_eq!(plan[field], result[field]);
        assert_eq!(preview[field], result[field]);
    }
    result
}

#[test]
fn disconnect_selects_whole_nets_and_preserves_wire_identity() {
    let (mut b, sheet) = inverter();
    let result = b
        .patch(
            json!([{"op":"disconnect_net","circuit_agent_id":sheet["agent_id"],
        "endpoints":[{"label":"A","port":"io"},{"component":{"id":2},"port":"in0"},{"component":1,"port":0}]}]),
            true,
        )
        .unwrap();
    let change = &result["changes"][0];
    assert_eq!(
        change["affected_nets"],
        json!([{"net_id":0,"endpoints":[{"id":1,"port":0},{"id":2,"port":1}],"tunnels":[],"wire_ids":[6]}])
    );
    assert_eq!(change["removed_wires"], json!([sheet["wires"][0]]));
    assert_eq!(
        result["final"][0]["wires"],
        json!([sheet["wires"][1], sheet["wires"][2]])
    );
    let result = plan_and_commit(
        &mut b,
        json!({"op":"disconnect_net","owner_agent_id":sheet["agent_id"],
        "components":[{"agent_id":sheet["components"][1]["agent_id"]}]}),
    );
    assert_eq!(result["final"][0]["wires"], json!([sheet["wires"][2]]));
    assert_eq!(result["final"][0]["components"], sheet["components"]);
    let identity = &result["identity"];
    let lineage = identity["lineage"].as_array().unwrap();
    assert_eq!(lineage.len(), 2);
    for edge in lineage {
        assert_eq!(edge["kind"], "remove");
        let object = &identity["objects"][edge["from"].as_u64().unwrap() as usize];
        assert_eq!(object["kind"], "wire");
        assert_eq!(object["present"], false);
        assert!(
            identity["operations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["object"] == edge["from"]
                    && e["field_path"] == "removed_wires"
                    && e["role"] == "remove")
        );
    }
}

#[test]
fn retained_abutments_and_dangling_stubs_are_explicit() {
    let mut b = Board::new();
    let prefix = json!([
        {"op":"add_circuit","name":"Other","alias":"s"},
        {"op":"add_component","circuit_alias":"s","alias":"a","kind":"Pin","position":[0,0]},
        {"op":"add_component","circuit_alias":"s","kind":"Pin","position":[0,0],"properties":{"output":true,"facing":"west"}},
        {"op":"add_component","circuit_alias":"s","kind":"Pin","position":[0,100]},
        {"op":"add_raw_wire","circuit_alias":"s","from":[0,100],"to":[100,100]}
    ]);
    let result = b.call("project_plan",json!({"prefix_ops":prefix,"op":{"op":"disconnect_net","circuit_alias":"s","components":[{"alias":"a"},{"id":3}]}})).unwrap();
    assert_eq!(
        result["proposal"]["retained_abutments"],
        json!([{"net_id":1,"position":[0,0],"endpoints":[{"id":1,"port":0},{"id":2,"port":0}]}])
    );
    assert_eq!(result["proposal"]["affected_nets"][0]["net_id"], 0);
    b.patch(prefix, false).unwrap();
    let result = plan_and_commit(
        &mut b,
        json!({"op":"reroute_nets","circuit":2,"components":[{"id":3}]}),
    );
    let change = &result["changes"][0];
    assert_eq!(change["skipped_nets"], json!([0]));
    assert_eq!(change["rerouted_nets"], 0);
    assert_eq!(change["removed_wires"][0]["id"], 4);
    assert_eq!(result["final"][1]["wires"], json!([]));
}

#[test]
fn moving_and_turning_a_wired_gate_preserves_behavior_and_frozen_wires() {
    let (mut b, sheet) = inverter();
    b.call("project_save", json!({})).unwrap();
    let result = plan_and_commit(
        &mut b,
        json!({"op":"reroute_nets","circuit":1,"explain":true,
        "moves":[{"target":{"id":2},"position":{"x":{"of":{"id":2},"feature":"anchor","delta":40},"y":200},"facing":"south"}]}),
    );
    let change = &result["changes"][0];
    assert_eq!(change["moved_components"][0]["position"], json!([240, 200]));
    assert_eq!(change["moved_components"][0]["facing"], "south");
    assert_eq!(change["rerouted_nets"], 2);
    assert_eq!(change["nets"][0]["net_id"], 1);
    assert_eq!(change["nets"][1]["net_id"], 0);
    assert_eq!(
        change["nets"][0]["explanation"]["policy"]["tunnel_policy"],
        "never"
    );
    assert_eq!(result["final"][0]["wires"][0], sheet["wires"][2]);
    assert_eq!(change["removed_wires"].as_array().unwrap().len(), 2);
    for field in ["position", "facing", "ports"] {
        assert!(
            result["identity"]["operations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["field_path"] == format!("moves[0].{field}") && e["role"] == "write")
        );
    }
    let proof = b
        .call("circuit_equivalence", json!({"other_path":"board.lrs"}))
        .unwrap();
    assert_eq!(proof["proof"], "exhaustive");
    assert_eq!(proof["equivalent"], true, "{proof}");
}

#[test]
fn in_place_guides_and_tunnel_preservation_use_the_batch_router() {
    let (mut b, sheet) = inverter();
    let endpoint = json!({"id":1,"port":0});
    let guided = plan_and_commit(
        &mut b,
        json!({"op":"reroute_nets","circuit":1,"endpoints":[endpoint],
        "order":"optimized","policy":{"preset":"low_crossing"},"explain":true,
        "net_overrides":[{"endpoint":endpoint,"waypoints":[[80,-80]],"hard_limits":{"max_crossings":0}}]}),
    );
    assert_eq!(guided["changes"][0]["routing_order"], json!([0]));
    assert!(guided["changes"][0]["nets"][0]["explanation"]["measured"].is_object());
    assert!(
        guided["changes"][0]["wires"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| (0..2).all(|i| {
                let v = [80, -80][i];
                w["from"][i].as_i64().unwrap() <= v && w["to"][i].as_i64().unwrap() >= v
            }))
    );
    assert_eq!(guided["final"][0]["wires"][0], sheet["wires"][1]);
    assert_eq!(guided["final"][0]["wires"][1], sheet["wires"][2]);
    let tunneled = plan_and_commit(
        &mut b,
        json!({"op":"reroute_nets","circuit":1,"endpoints":[endpoint],
        "policy":{"tunnel_policy":"explicit"},"net_overrides":[{"endpoint":endpoint,"style":"tunnel","name":"Bus"}]}),
    );
    let tunnels = &tunneled["changes"][0]["tunnels"];
    assert_eq!(tunnels.as_array().unwrap().len(), 2);
    for remove in [false, true] {
        let result = b.patch(json!([{"op":"disconnect_net","circuit":1,"endpoints":[endpoint],"remove_tunnels":remove}]),true).unwrap();
        let change = &result["changes"][0];
        assert_eq!(
            change["removed_tunnels"],
            if remove { tunnels.clone() } else { json!([]) }
        );
        assert_eq!(
            change["affected_nets"][0]["endpoints"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            result["final"][0]["components"].as_array().unwrap().len(),
            if remove { 5 } else { 7 }
        );
    }
    let retained = plan_and_commit(
        &mut b,
        json!({"op":"reroute_nets","circuit":1,"endpoints":[endpoint]}),
    );
    assert_eq!(retained["changes"][0]["removed_tunnels"], json!([]));
    assert_eq!(
        retained["final"][0]["components"],
        tunneled["final"][0]["components"]
    );
    let replaced = plan_and_commit(
        &mut b,
        json!({"op":"reroute_nets","circuit":1,"endpoints":[endpoint],"replace_tunnels":true}),
    );
    assert_eq!(replaced["changes"][0]["removed_tunnels"], *tunnels);
    assert_eq!(replaced["changes"][0]["nets"][0]["mode"], "wire");
    assert_eq!(replaced["final"][0]["components"], sheet["components"]);
    assert_eq!(replaced["final"][0]["wires"][1], sheet["wires"][2]);
}

#[test]
fn pin_swap_resolves_both_positions_before_moving_and_includes_explicit_nets() {
    let (mut b, _) = inverter();
    b.call("project_save", json!({})).unwrap();
    let result = plan_and_commit(
        &mut b,
        json!({"op":"reroute_nets","circuit":1,
        "endpoints":[{"id":3,"port":0}],"components":[{"id":5}],
        "moves":[
            {"target":{"id":1},"position":{"x":0,"y":{"of":{"id":4},"feature":"anchor"}}},
            {"target":{"id":4},"position":{"x":0,"y":{"of":{"id":1},"feature":"anchor"}}}
        ]}),
    );
    let change = &result["changes"][0];
    assert_eq!(change["rerouted_nets"], 3);
    assert_eq!(change["moved_components"][0]["position"], json!([0, 100]));
    assert_eq!(change["moved_components"][1]["position"], json!([0, 0]));
    let proof = b
        .call("circuit_equivalence", json!({"other_path":"board.lrs"}))
        .unwrap();
    assert_eq!(proof["equivalent"], true, "{proof}");
}

#[test]
fn tap_constraints_survive_normalization_and_are_checked_after_later_edits() {
    let mut b = Board::new();
    let prefix = json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[300,0],"properties":{"output":true,"facing":"west"}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[300,100],"properties":{"output":true,"facing":"west"}},
        {"op":"connect_net","circuit":1,"endpoints":[{"id":1,"port":0},{"id":2,"port":0},{"id":3,"port":0}]}
    ]);
    let op = json!({"op":"reroute_nets","circuit":1,"components":[{"id":1}],
        "net_overrides":[{"endpoint":{"id":3,"port":0},"root":{"id":1,"port":0},
            "taps":[{"endpoint":{"id":3,"port":0},"at":[150,0]}],"tap_search":"bounded"}]});
    let planned = b
        .call("project_plan", json!({"prefix_ops":prefix,"op":op}))
        .unwrap();
    assert_eq!(
        planned["proposal"]["nets"][0]["explanation"]["junctions"],
        json!([[150, 0]])
    );
    let before = b.snapshot();
    let mut ops = prefix.as_array().unwrap().clone();
    ops.push(planned["resolved_op"].clone());
    ops.push(json!({"op":"disconnect_net","circuit":1,"components":[{"id":3}]}));
    let e = b.patch(json!(ops), false).unwrap_err();
    assert_eq!(e.details["constraint_op_index"], 4);
    assert_eq!(e.details["phase"], "normalize");
    assert_eq!(b.snapshot(), before);
}

#[test]
fn malformed_selections_and_blocked_reroutes_roll_back_the_whole_patch() {
    let (mut b, _) = inverter();
    let original = b.snapshot();
    for op in [
        json!({"op":"disconnect_net","circuit":1}),
        json!({"op":"disconnect_net","circuit":1,"components":[]}),
        json!({"op":"disconnect_net","circuit":1,"endpoints":null}),
        json!({"op":"disconnect_net","circuit":1,"components":[{"id":1}],"remove_tunnels":null}),
        json!({"op":"disconnect_net","circuit":1,"components":[{"id":1}],"unknown":1}),
        json!({"op":"reroute_nets","circuit":1}),
        json!({"op":"reroute_nets","circuit":1,"moves":[]}),
        json!({"op":"reroute_nets","circuit":1,"moves":[[{"id":2},[200,20]]]}),
        json!({"op":"reroute_nets","circuit":1,"moves":[{"target":{"id":2},"position":[220,20],"facing":null}]}),
        json!({"op":"reroute_nets","circuit":1,"moves":[{"target":{"id":2},"position":[220,20],"facing":"East"}]}),
        json!({"op":"reroute_nets","circuit":1,"moves":[{"target":{"id":2},"position":[220,20],"extra":true}]}),
        json!({"op":"reroute_nets","circuit":1,"moves":[{"target":{"id":2},"position":[210,5]}]}),
        json!({"op":"reroute_nets","circuit":1,"moves":[{"target":{"id":2},"position":[220,20]},{"target":{"id":2},"position":[220,20]}]}),
        json!({"op":"reroute_nets","circuit":1,"endpoints":[{"id":1,"port":0}],"net_overrides":[{"endpoint":{"id":3,"port":0}}]}),
    ] {
        let error = b.patch(json!([op]), false).unwrap_err();
        assert_eq!(error.details["op_index"], 0, "{op}");
        assert!(error.details["field_path"].is_string());
    }
    for (position, options, code) in [
        (json!([420, 0]), json!([]), "placement_blocked"),
        (json!([200, 100]), json!([]), "placement_blocked"),
        (
            json!([220, 0]),
            json!([{"endpoint":{"id":1,"port":0},"waypoints":[[0,100]],"route_mode":"direct"}]),
            "route_blocked",
        ),
        (
            json!([220, 0]),
            json!([{"endpoint":{"id":1,"port":0},"hard_limits":{"max_wire_length":1}}]),
            "invalid_edit",
        ),
    ] {
        let error = b.patch(json!([
            {"op":"add_component","kind":"Pin","position":[600,0],"circuit":1},
            {"op":"reroute_nets","circuit":1,"moves":[{"target":{"id":2},"position":position}],"net_overrides":options}
        ]),false).unwrap_err();
        assert_eq!(error.code, code, "{error:?}");
        if code == "invalid_edit" {
            assert_eq!(error.details["net_index"], 1);
            assert_eq!(
                error.details["field_path"],
                "net_overrides[0].hard_limits.max_wire_length"
            );
        }
        if code == "route_blocked" {
            assert_eq!(error.details["net_index"], 1);
            assert_eq!(error.details["field_path"], "net_overrides[0].waypoints[0]");
        }
        assert_eq!(b.snapshot(), original);
    }
}

#[test]
fn branch_permutations_are_explicit_and_preserve_the_routed_signal() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Splitter","position":[0,0],"properties":{"input_bits":3,"fanout":2}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[200,-20],"properties":{"output":true,"bits":2,"facing":"west"}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[200,60],"properties":{"output":true,"facing":"west"}},
        {"op":"route_nets","circuit":1,"nets":[
            {"endpoints":[{"id":1,"port":1},{"id":2,"port":0}]},
            {"endpoints":[{"id":1,"port":2},{"id":3,"port":0}]}]}
    ]),false).unwrap();
    let op = |perm: Value| json!({"op":"reroute_nets","circuit":1,"moves":[{"target":{"id":1},"position":[0,0],"appearance":"right","branch_permutation":perm}]});
    let before = b.snapshot();
    assert!(b.patch(json!([op(json!([0, 0]))]), false).is_err());
    assert_eq!(b.snapshot(), before);
    let result = plan_and_commit(&mut b, op(json!([1, 0])));
    let split = &result["changes"][0]["moved_components"][0];
    assert_eq!(split["mapping"], json!([1, 1, 0]));
    assert_eq!(split["ports"][2]["bits"], 2);
    assert_eq!(result["check"]["ok"], true);
}
