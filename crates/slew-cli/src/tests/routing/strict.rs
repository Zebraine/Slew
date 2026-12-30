use super::{Board, Value, json};

fn pins(x: i32) -> Vec<Value> {
    vec![
        json!({"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]}),
        json!({"op":"add_component","circuit":1,"kind":"Pin","position":[x,0],"properties":{"facing":"west","output":true}}),
    ]
}

fn route(batch: bool, policy: Value, fields: Value) -> Value {
    let mut net = json!({"endpoints":[{"id":1,"port":0},{"id":2,"port":0}]});
    net.as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    if batch {
        json!({"op":"route_nets","circuit":1,"policy":policy,"nets":[net],"explain":true})
    } else {
        net.as_object_mut().unwrap().extend(
            json!({"op":"connect_net","circuit":1,"policy":policy,"explain":true})
                .as_object()
                .unwrap()
                .clone(),
        );
        net
    }
}

#[test]
fn w3_single_and_batch_resolve_one_policy() {
    let mut b = Board::new();
    b.patch(json!(pins(2000)), false).unwrap();
    let before = b.snapshot();
    for (policy, style, trigger) in [
        (json!({}), "auto", None),
        (
            json!({"tunnel_policy":"explicit"}),
            "tunnel",
            Some("explicit"),
        ),
        (json!({"tunnel_policy":"explicit"}), "auto", None),
        (json!({"tunnel_policy":"blocked"}), "auto", None),
        (
            json!({"tunnel_policy":"global_only","max_fanout_direct":2}),
            "auto",
            Some("global_fanout"),
        ),
        (
            json!({"tunnel_policy":"congested","max_wire_span":100}),
            "auto",
            Some("span"),
        ),
        (json!({"tunnel_policy":"auto"}), "auto", Some("span")),
        (json!({"tunnel_policy":"auto"}), "wire", None),
    ] {
        let mut decisions = Vec::new();
        for batch in [false, true] {
            let result = b
                .patch(
                    json!([route(
                        batch,
                        policy.clone(),
                        json!({"style":style,"corner":"auto","waypoints":[]})
                    )]),
                    true,
                )
                .unwrap();
            let change = &result["changes"][0];
            let d = if batch {
                &change["nets"][0]["explanation"]
            } else {
                &change["explanation"]
            };
            assert_eq!(d["order"], "request");
            assert_eq!(d["allow_reverse"], false);
            assert_eq!(d["tunnel_trigger"], json!(trigger));
            assert!(d["candidate_count"].as_u64().unwrap() > 0);
            assert_eq!(d["endpoint_order"], json!([[1, 0], [2, 0]]));
            decisions.push(d.clone());
        }
        assert_eq!(decisions[0], decisions[1]);
    }
    for batch in [false, true] {
        for (policy, fields, path) in [
            (json!({}), json!({"style":"tunnel"}), "policy.tunnel_policy"),
            (
                json!({"zero_tunnel":true}),
                json!({"style":"tunnel"}),
                "policy.zero_tunnel",
            ),
            (
                json!({"tunnel_policy":"blocked"}),
                json!({"style":"tunnel"}),
                "policy.tunnel_policy",
            ),
            (
                json!({"max_wire_span":100}),
                json!({}),
                "policy.max_wire_span",
            ),
            (json!({}), json!({"name":"unused"}), "name"),
            (json!({}), json!({"name_mode":"exact"}), "name_mode"),
            (
                json!({}),
                json!({"root":{"id":1,"port":0},"allow_reverse":true}),
                "allow_reverse",
            ),
            (
                json!({"tunnel_policy":"explicit"}),
                json!({"style":"tunnel","trunk":{"x":80}}),
                "trunk",
            ),
        ] {
            let e = b
                .patch(json!([route(batch, policy, fields)]), false)
                .unwrap_err();
            let prefix = if batch && !path.starts_with("policy.") {
                "nets[0]."
            } else {
                ""
            };
            assert_eq!(e.details["field_path"], format!("{prefix}{path}"), "{e:?}");
        }
    }
    for (key, path) in [
        ("intent", "ops[0].intent"),
        ("fallback", "ops[0].fallback"),
        ("tunnel_name", "ops[0].tunnel_name"),
    ] {
        let op = route(false, json!({}), json!({key:"legacy"}));
        assert_eq!(
            b.patch(json!([op]), false).unwrap_err().details["field_path"],
            path
        );
    }
    for (policy, fields, path) in [
        (json!({"intent":"legacy"}), json!({}), "policy.intent"),
        (
            json!({"tunnel_policy":"legacy"}),
            json!({}),
            "policy.tunnel_policy",
        ),
        (
            json!({"max_wire_span":99}),
            json!({}),
            "policy.max_wire_span",
        ),
        (json!({}), json!({"fallback":"tunnel"}), "nets[0].fallback"),
        (
            json!({}),
            json!({"tap_search":"unknown"}),
            "nets[0].tap_search",
        ),
    ] {
        let e = b
            .patch(json!([route(true, policy, fields)]), false)
            .unwrap_err();
        assert_eq!(e.details["field_path"], format!("ops[0].{path}"));
    }
    for batch in [false, true] {
        let op = route(
            batch,
            json!({}),
            json!({"taps":[{"endpoint":{"id":2,"port":0},"at":[100,0]}]}),
        );
        let e = b
            .patch(
                json!([{"op":"add_component","kind":"Pin","position":[100,0],"circuit":1},op]),
                false,
            )
            .unwrap_err();
        assert_eq!(e.code, "route_blocked", "{e:?}");
        assert_eq!(e.details["endpoint_index"], 1);
        assert_eq!(
            e.details["field_path"],
            if batch {
                "nets[0].taps[0].at"
            } else {
                "taps[0].at"
            }
        );
    }
    assert_eq!(b.snapshot(), before);
}

#[test]
fn w3_exact_tunnel_is_a_final_invariant_only_when_created() {
    let mut b = Board::new();
    b.patch(json!(pins(300)), false).unwrap();
    let before = b.snapshot();
    for batch in [false, true] {
        let op = route(
            batch,
            json!({"tunnel_policy":"explicit"}),
            json!({"style":"tunnel","name":"DATA"}),
        );
        let e=b.patch(json!([op,{"op":"update_component","id":3,"circuit":1,"properties":{"label":"Renamed"}}]),false).unwrap_err();
        assert_eq!(e.details["reason"], "altered_tunnel", "{e:?}");
        assert_eq!(e.details["constraint_op_index"], 0);
        assert_eq!(e.details["op_indices"], json!([1]));
        assert_eq!(
            e.details["field_path"],
            if batch { "nets[0].name" } else { "name" }
        );
        let wire = route(
            batch,
            json!({"tunnel_policy":"blocked"}),
            json!({"name":"DATA"}),
        );
        b.patch(json!([wire,{"op":"remove_wire","circuit":1,"id":3}]), true)
            .unwrap();
    }
    assert_eq!(b.snapshot(), before);
}

#[test]
fn w3_a_later_bypass_fails_even_though_the_tap_survives() {
    let mut board = Board::new();
    let mut base = pins(240);
    base[1]["position"] = json!([240, 120]);
    board.patch(json!(base), false).unwrap();
    let before = board.snapshot();
    for batch in [false, true] {
        let op = route(
            batch,
            json!({}),
            json!({"trunk":{"x":100},"taps":[{"endpoint":{"id":2,"port":0},"at":[100,120]}]}),
        );
        let result = board.patch(json!([op]), true).unwrap();
        let spine = &result["changes"][0]["wires"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["from"] == json!([100, 0]) && w["to"] == json!([100, 120]))
            .unwrap()["id"];
        let link =
            json!({"op":"add_raw_polyline","circuit":1,"points":[[180,120],[180,60],[100,60]]});
        let unrelated = json!({"op":"add_raw_wire","circuit":1,"from":[50,0],"to":[50,-40]});
        let e = board
            .patch(json!([op, link, unrelated]), false)
            .unwrap_err();
        assert_eq!(e.details["reason"], "candidate_bypass", "{e:?}");
        assert_eq!(e.details["phase"], "normalize");
        assert_eq!(e.details["conflict_point"], json!([100, 60]));
        assert_eq!(e.details["constraint_op_index"], 0);
        assert_eq!(e.details["endpoint_index"], 1);
        assert_eq!(e.details["op_indices"], json!([0, 1]));
        assert_eq!(
            e.details["field_path"],
            if batch {
                "nets[0].taps[0].at"
            } else {
                "taps[0].at"
            }
        );
        let e=board.patch(json!([op,{"op":"remove_wire","circuit":1,"id":spine},{"op":"add_raw_wire","circuit":1,"from":[100,0],"to":[100,120]}]),false).unwrap_err();
        assert_eq!(e.details["reason"], "removed_spine", "{e:?}");
        assert_eq!(board.snapshot(), before);
    }
}

#[test]
fn w3_geometry_checks_staged_contacts_raw_escape_and_atomic_rollback() {
    let mut b = Board::new();
    let initial = b.snapshot();
    let mut base = pins(200);
    base.push(json!({"op":"add_raw_wire","circuit":1,"from":[100,-80],"to":[100,80]}));
    let checked = json!({"op":"add_wire","circuit":1,"from":[0,0],"to":[200,0],"contacts":[
        {"endpoint":{"id":1,"port":0},"at":[0,0]},{"endpoint":{"id":2,"port":0},"at":[200,0]}]});
    let mut ops = base.clone();
    ops.push(checked.clone());
    let result = b.patch(json!(ops), true).unwrap();
    assert_eq!(
        result["changes"][3]["wire_ids"].as_array().unwrap().len(),
        1
    );
    let mut via = checked.clone();
    via["contacts"]
        .as_array_mut()
        .unwrap()
        .push(json!({"wire":{"id":3},"at":[100,0]}));
    ops[3] = via;
    let result = b.patch(json!(ops), true).unwrap();
    assert_eq!(
        result["changes"][3]["wire_ids"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        result["changes"][2]["wire_ids"].as_array().unwrap().len(),
        2
    );
    for (points, reason) in [
        (json!([]), "point_count"),
        (json!([[0, 0], [0, 0]]), "zero_length"),
        (json!([[10, 0], [20, 10]]), "missing_corner"),
        (json!([[0, 0], [50, 0], [30, 0]]), "reversal"),
        (
            json!([[10, 0], [60, 0], [60, 40], [30, 40], [30, -10]]),
            "self_contact",
        ),
        (json!([[10, 0], [100, 0], [100, 100]]), "turn_on_wire"),
        (json!([[100, -100], [100, 10]]), "overlap"),
        (json!([[100, 0], [150, 0]]), "turn_on_wire"),
        (json!([[0, 0], [60, 0]]), "foreign_contact"),
        (json!([[10, 0], [40, 1]]), "off_grid"),
        (json!([[10, 0], [1000010, 0]]), "out_of_range"),
    ] {
        let mut ops = base.clone();
        ops.push(json!({"op":"add_polyline","circuit":1,"points":points}));
        let e = b.patch(json!(ops), false).unwrap_err();
        assert_eq!(e.details["op_index"], 3);
        assert_eq!(e.details["reason"], reason, "{points:?} {e:?}");
        assert_eq!(b.snapshot(), initial);
    }
    let mut ops = vec![
        json!({"op":"add_component","kind":"ROM","circuit":1,"position":[100,0]}),
        json!({"op":"add_polyline","circuit":1,"points":[[-200,0],[300,0]]}),
    ];
    assert_eq!(
        b.patch(json!(ops), false).unwrap_err().details["reason"],
        "body"
    );
    ops[1]["op"] = "add_raw_polyline".into();
    assert_eq!(
        b.patch(json!(ops), false).unwrap()["changes"][1]["collision_checks"],
        false
    );
}

#[test]
fn w3_pair_errors_name_original_fields_and_report_real_attempts() {
    let mut b = Board::new();
    b.patch(json!(pins(500000)), false).unwrap();
    let mut op =
        json!({"op":"connect_ports","circuit":1,"from":{"id":1,"port":0},"to":{"id":2,"port":0}});
    let e = b.patch(json!([op]), true).unwrap_err();
    assert_eq!(e.details["field_path"], "to");
    assert_eq!(e.details["endpoint_index"], 1);
    assert!(e.details.get("conflict_point").is_none());
    assert_eq!(e.details["blockers"], json!([]));
    assert!(e.details["windows"].as_array().unwrap().len() >= 2);
    assert_eq!(e.details, b.patch(json!([op]), true).unwrap_err().details);
    for field in ["from", "to"] {
        op[field]["port"] = json!("invalid");
        assert_eq!(
            b.patch(json!([op]), true).unwrap_err().details["field_path"],
            format!("{field}.port")
        );
        op[field]["port"] = 0.into();
    }
}

#[test]
fn w3_placement_search_counts_distinct_positions_and_bounds_samples() {
    let mut b = Board::new();
    let before = b.snapshot();
    let mut ops =
        vec![json!({"op":"add_component","circuit":1,"kind":"NOT Gate","position":[0,0]})];
    for y in (-400..=400).step_by(20) {
        if y != 0 {
            ops.push(json!({"op":"add_raw_wire","circuit":1,"from":[-600,y],"to":[600,y]}));
        }
    }
    ops.push(json!({"op":"extract_subcircuit","appearance":{"kind":"default"},"name":"Child","circuit":1,"components":[{"id":1}]}));
    let e = b.patch(json!(ops), false).unwrap_err();
    assert_eq!(e.code, "placement_blocked", "{e:?}");
    assert_eq!(e.details["candidate_count"], 1201);
    assert_eq!(e.details["blockers"].as_array().unwrap().len(), 8);
    assert_eq!(e.details["truncated"], true);
    assert_eq!(e.details, b.patch(json!(ops), false).unwrap_err().details);
    assert_eq!(b.snapshot(), before);
}

#[test]
fn tidy_soft_text_reports_the_owner_and_strict_final_checks_are_atomic() {
    let mut board = Board::new();
    let mut ops = pins(200);
    ops.push(
        json!({"op":"add_component","kind":"Pin","circuit":1,"position":[110,40],
        "properties":{"label":"Notice","label_facing":"north"}}),
    );
    board.patch(json!(ops), false).unwrap();
    let before = board.snapshot();
    let guide = json!({"route_mode":"direct","waypoints":[[100,0]]});
    let hard = route(false, json!({"avoid_labels":"estimated"}), guide.clone());
    let blocked = board.patch(json!([hard]), true).unwrap_err();
    assert_eq!(blocked.details["blockers"][0]["reason"], "label_keepout");
    assert_eq!(blocked.details["blockers"][0]["component_id"], 3);
    assert_eq!(
        blocked.details["blocker_summary"]["top_components"][0]["component_id"],
        3
    );
    let policy = json!({"quality":"tidy","avoid_labels":"estimated","label_policy":"soft"});
    let mut op = route(false, policy.clone(), guide.clone());
    let plan = board
        .call(
            "project_plan",
            json!({"op":op,"inspect":["metrics"],"metrics_options":{"quality":true}}),
        )
        .unwrap();
    let selected = &plan["proposal"]["explanation"];
    assert_eq!(selected["label_hits"][0]["owner"], 3);
    assert_eq!(selected["label_hits"][0]["relation"], "unrelated");
    assert_eq!(selected["score"]["length"], 200);
    assert!(selected["score"]["soft_text"].as_u64().unwrap() > 0);
    assert_eq!(
        selected["score"]["total"].as_u64().unwrap(),
        200 + selected["score"]["soft_text"].as_u64().unwrap()
    );
    assert_eq!(selected["pops_used"], 0);
    let mut batch = route(true, policy, guide);
    batch["op"] = "connect_nets".into();
    let dry = board.patch(json!([batch]), true).unwrap();
    assert_eq!(
        dry["changes"][0]["nets"][0]["explanation"]["score"],
        selected["score"]
    );
    op["forbid_unrelated_label_hits"] = true.into();
    let err = board.patch(json!([op]), false).unwrap_err();
    assert_eq!(err.details["reason"], "unrelated_label_hit");
    assert_eq!(err.details["label_hit"]["owner"]["id"], 3);
    let moved =
        json!({"op":"update_component","id":3,"circuit":1,"properties":{"label_facing":"south"}});
    assert!(board.patch(json!([op, moved]), true).is_ok());
    op["keepouts"] = json!([[[51, -2], [53, 2]]]);
    let err = board.patch(json!([op]), false).unwrap_err();
    assert_eq!(err.details["reason"], "keepout");
    assert_eq!(board.snapshot(), before);
}

#[test]
fn routing_options_are_typed_and_defaults_preserve_legacy_wires() {
    let mut b = Board::new();
    b.patch(json!(pins(200)), false).unwrap();
    let before = b.snapshot();
    let old = route(false, json!({"avoid_labels":"estimated"}), json!({}));
    let base = b.patch(json!([old]), true).unwrap();
    let mut op = old.clone();
    op["quality"] = "legacy".into();
    op["label_policy"] = "hard".into();
    let explicit = b.patch(json!([op]), true).unwrap();
    assert_eq!(explicit["changes"][0]["wires"], base["changes"][0]["wires"]);
    assert_eq!(
        explicit["changes"][0]["explanation"]["pops_used"],
        base["changes"][0]["explanation"]["pops_used"]
    );
    assert!(base["changes"][0]["explanation"].get("score").is_none());
    for bad in [
        json!({"quality":true}),
        json!({"quality":"balanced"}),
        json!({"label_policy":"strict"}),
        json!({"quality":null}),
        json!({"label_policy":null}),
        json!({"forbid_unrelated_label_hits":true}),
        json!({"avoid_labels":"none","label_policy":"hard"}),
        json!({"label_policy":"soft"}),
    ] {
        let mut op = route(false, json!({}), json!({}));
        op.as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        assert!(b.patch(json!([op]), false).is_err(), "{bad}");
        assert!(
            b.patch(json!([route(true, bad.clone(), json!({}))]), false)
                .is_err(),
            "{bad}"
        );
    }
    assert_eq!(b.snapshot(), before);
}
