use super::{Board, Value, json};

fn setup() -> Vec<Value> {
    vec![
        json!({"op":"add_component","circuit":1,"kind":"Pin","alias":"a","position":[0,0]}),
        json!({"op":"add_component","circuit":1,"kind":"Pin","alias":"b","position":[200,80],"properties":{"facing":"west","output":true}}),
        json!({"op":"add_component","circuit":1,"kind":"Pin","alias":"block","position":[100,0],"properties":{"facing":"west"}}),
    ]
}

#[test]
fn trunk_errors_report_resolved_ports_and_leave_no_partial_edits() {
    let mut board = Board::new();
    let before = board.snapshot();
    let a = json!({"alias":"a","port":0});
    let b = json!({"alias":"b","port":0});
    for (fields, code, index, point) in [
        (json!({"trunk":null}), "invalid_arguments", None, None),
        (json!({"trunk":{"x":40,"y":20}}), "invalid_edit", None, None),
        (json!({"trunk":{"x":43}}), "invalid_route", None, None),
        (
            json!({"trunk":[[40,40],[80]]}),
            "invalid_edit",
            Some(1),
            None,
        ),
        (
            json!({"trunk":[[40,40],{"x":80}]}),
            "invalid_edit",
            Some(1),
            None,
        ),
        (
            json!({"trunk":[[40,40],[80,43]]}),
            "invalid_route",
            Some(1),
            Some([80, 43]),
        ),
        (
            json!({"trunk":{"x":40},"waypoints":[[40,40]]}),
            "invalid_route",
            None,
            None,
        ),
        (
            json!({"trunk":{"y":40},"style":"tunnel"}),
            "invalid_edit",
            None,
            None,
        ),
        (
            json!({"trunk":{"x":160}}),
            "route_blocked",
            None,
            Some([100, 0]),
        ),
        (
            json!({"trunk":[[40,0],[160,0]]}),
            "route_blocked",
            Some(1),
            Some([100, 0]),
        ),
    ] {
        for batch in [false, true] {
            let mut op = if batch {
                json!({"op":"route_nets","circuit":1,"nets":[
                    {"endpoints":[a,a]}, {"endpoints":[a,b],"route_mode":"direct"}]})
            } else {
                json!({"op":"connect_ports","circuit":1,"from":a,"to":b,
                    "route_mode":"direct","policy":{"tunnel_policy":"blocked"}})
            };
            let target = if batch { &mut op["nets"][1] } else { &mut op };
            target
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            let mut ops = setup();
            ops.push(op);
            let err = board.patch(json!(ops), false).unwrap_err();
            assert_eq!(err.code, code, "{ops:?} {err:?}");
            assert_eq!(err.details["op_index"], 3);
            if code == "invalid_arguments" {
                assert_eq!(
                    err.details["field_path"],
                    if batch {
                        "ops[3].nets[1].trunk"
                    } else {
                        "ops[3].trunk"
                    }
                );
                assert_eq!(board.snapshot(), before);
                continue;
            }
            assert_eq!(err.details["circuit"], 1);
            assert_eq!(err.details["ports"], json!([[1, 0], [2, 0]]));
            if batch {
                assert_eq!(err.details["net_index"], 1);
            }
            assert_eq!(err.details["waypoint_index"], json!(index));
            if fields["trunk"] == json!({"x":43}) || point == Some([80, 43]) {
                assert_eq!(err.details["reason"], "off_grid");
                let field = if index.is_some() { "trunk[1]" } else { "trunk" };
                let prefix = if batch { "nets[1]." } else { "" };
                assert_eq!(err.details["field_path"], format!("{prefix}{field}"));
            }
            assert_eq!(err.details["conflict_point"], json!(point));
            assert_eq!(board.snapshot(), before);
        }
    }
    let mut ops = setup();
    ops.push(json!({"op":"connect_net","circuit":1,"endpoints":[a,b],
        "trunk":{"y":40},"name":"Bus"}));
    let err = board.patch(json!(ops), false).unwrap_err();
    assert_eq!(err.code, "invalid_edit");
    assert!(err.message.contains("tunnel name"));
    assert_eq!(err.details["ports"], json!([[1, 0], [2, 0]]));
    assert_eq!(board.snapshot(), before);
}

#[test]
fn guide_errors_identify_the_failing_net_and_roll_back_the_patch() {
    let mut board = Board::new();
    let before = board.snapshot();
    let a = json!({"alias":"a","port":"io"});
    let b = json!({"alias":"b","port":0});
    for (fields, code, waypoint, conflict) in [
        (
            json!({"waypoints":[[30,30],{"x":40,"y":60,"z":0}]}),
            "invalid_arguments",
            json!(1),
            Value::Null,
        ),
        (
            json!({"waypoints":[[50,20],[1000010,20]]}),
            "invalid_route",
            json!(1),
            json!([1000010, 20]),
        ),
        (
            json!({"waypoints":[[50,20],[93,20]]}),
            "invalid_route",
            json!(1),
            json!([93, 20]),
        ),
        (
            json!({"waypoints":[{"x":50},{"x":100}]}),
            "invalid_route",
            json!(1),
            Value::Null,
        ),
        (
            json!({"waypoints":[[50,20],{"x":100},[100,0]]}),
            "route_blocked",
            json!(1),
            json!([100, 0]),
        ),
        (
            json!({"route_mode":"direct","corner":"hv"}),
            "route_blocked",
            Value::Null,
            json!([100, 0]),
        ),
        (
            json!({"route_mode":"direct","style":"tunnel"}),
            "invalid_edit",
            Value::Null,
            Value::Null,
        ),
    ] {
        for batch in [false, true] {
            let mut op = if batch {
                json!({"op":"route_nets","circuit":1,"policy":{"tunnel_policy":"auto"},
                    "nets":[{"endpoints":[a,a]}, {"endpoints":[a,b]}]})
            } else {
                json!({"op":"connect_ports","circuit":1,"from":a,"to":b,"policy":{"tunnel_policy":"blocked"}})
            };
            let target = if batch { &mut op["nets"][1] } else { &mut op };
            target
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            let mut ops = setup();
            ops.push(op);
            let err = board.patch(json!(ops), false).unwrap_err();
            assert_eq!(err.code, code, "{ops:?} {err:?}");
            assert_eq!(err.details["op_index"], 3);
            assert_eq!(err.details["waypoint_index"], waypoint);
            assert_eq!(err.details["conflict_point"], conflict);
            if conflict == json!([1000010, 20]) {
                assert_eq!(err.details["axis"], "x");
                assert_eq!(err.details["nearest"], json!([1000000, 1000000]));
            }
            assert_eq!(err.details["circuit"], 1);
            assert_eq!(err.details["ports"], json!([[1, 0], [2, 0]]));
            if batch {
                assert_eq!(err.details["net_index"], 1);
            }
            assert_eq!(before, board.snapshot());
        }
    }
}

#[test]
fn connect_net_accepts_two_terminals_and_rejects_ambiguous_or_malformed_guides() {
    let mut board = Board::new();
    let mut ops = setup();
    let endpoints = json!([{"alias":"a","port":0},{"alias":"b","port":0}]);
    ops.push(json!({"op":"connect_net","circuit":1,"endpoints":endpoints,
        "waypoints":[{"x":40},{"y":40},[160,60]],"route_mode":"guided","corner":"vh"}));
    let preview = board.patch(json!(ops), true).unwrap();
    assert_eq!(preview["changes"][3]["mode"], "wire");
    assert!(preview["changes"][3].get("fallback").is_none());
    assert_eq!(preview["changes"][3]["waypoints"], ops[3]["waypoints"]);
    let mut named = ops.clone();
    named[3]["policy"] = json!({"tunnel_policy":"auto"});
    named[3]["name"] = json!("Bus");
    let err = board.patch(json!(named), true).unwrap_err();
    assert_eq!(err.code, "invalid_edit");
    assert!(err.message.contains("tunnel name"));
    ops[3]["endpoints"]
        .as_array_mut()
        .unwrap()
        .push(json!({"alias":"block","port":0}));
    let err = board.patch(json!(ops), true).unwrap_err();
    assert_eq!(err.code, "invalid_route");
    assert!(err.message.contains("two endpoints"));
    ops[3]["endpoints"] = endpoints;
    for fields in [
        json!({"route_mode":"unknown"}),
        json!({"corner":null}),
        json!({"waypoints":null}),
        json!({"waypoints":[[40]]}),
        json!({"waypoints":[{"x":30,"y":20,"z":0}]}),
        json!({"waypoints":[{"via_x":20}]}),
    ] {
        let mut bad = ops.clone();
        bad[3]
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let err = board.patch(json!(bad), true).unwrap_err();
        assert_eq!(err.code, "invalid_arguments", "{fields} {err:?}");
        assert_eq!(err.details["op_index"], 3);
    }
    assert_eq!(
        board.patch(json!(ops), false).unwrap()["changes"],
        preview["changes"]
    );
}

#[test]
fn unguided_retry_keeps_request_indices_and_search_evidence() {
    let mut b = Board::new();
    let mut ops = vec![];
    for (x, y) in [
        (0, 0),
        (500, 0),
        (0, 200),
        (200, 200),
        (10, 200),
        (0, 190),
        (0, 210),
    ] {
        ops.push(json!({"op":"add_component","kind":"Pin","position":[x,y],"circuit":1}));
    }
    b.patch(json!(ops), false).unwrap();
    let endpoints = json!([{"id":3,"port":0},{"id":4,"port":0}]);
    let mut op = json!({"op":"route_nets","circuit":1,"nets":[{"endpoints":[{"id":1,"port":0},{"id":2,"port":0}]},{"endpoints":endpoints}]});
    op["nets"][1]["allow_reverse"] = true.into();
    op["order"] = "optimized".into();
    let err = b.patch(json!([op]), false).unwrap_err();
    assert_eq!(err.code, "route_blocked");
    let d = err.details;
    assert_eq!(d["net_index"], 1);
    assert_eq!(d["blocked_nets"], json!([1]));
    assert_eq!(d["ports"], json!([[3, 0], [4, 0]]));
    assert_eq!(d["attribution"], "exact");
    assert_eq!(d["reason"], "window_exhausted");
    assert_eq!(d["search"]["pop_limit"], 40000);
    assert!(d["search"]["pops_used"].as_u64().unwrap() > 0);
    assert!(d["blockers"][0]["component_id"].is_number());
    assert!(d.get("conflict_point").is_none());
    // The last failed attempt normally reverses the endpoints. With reversal
    // disabled, search must still start at the sink and aim for the first root.
    assert_eq!(d["leg"]["from"], json!([0, 200]));
    let mut forward = op.clone();
    forward["order"] = "request".into();
    forward["nets"][1]["allow_reverse"] = false.into();
    let evidence = b.patch(json!([forward]), true).unwrap_err().details;
    assert_eq!(evidence["net_index"], 1);
    assert_eq!(evidence["trial_index"], 1);
    assert_eq!(evidence["leg"]["from"], json!([200, 200]));
    op["nets"][1]["allow_reverse"] = false.into();
    op["nets"][1]["route_mode"] = "guided".into();
    let d = b.patch(json!([op]), true).unwrap_err().details;
    assert_eq!(d["leg"]["to"], json!([200, 200]));
    assert!(d.get("conflict_point").is_none());
    op["nets"][1]["endpoints"][1]["port"] = "missing".into();
    let d = b.patch(json!([op]), true).unwrap_err().details;
    assert_eq!(d["field_path"], "nets[1].endpoints[1].port");
    assert_eq!(d["endpoint_index"], 1);
    assert_eq!(d["net_index"], 1);
}

#[test]
fn direct_collisions_and_search_limits_have_distinct_evidence() {
    let mut b = Board::new();
    let direct = json!({"op":"connect_net","circuit":1,"endpoints":[{"alias":"a","port":0},{"alias":"b","port":0}],
        "route_mode":"direct","corner":"hv"});
    for (obstacle, reason, id) in [
        (setup().pop().unwrap(), "foreign_contact", "component_id"),
        (
            json!({"op":"add_component","kind":"Pin","position":[100,0],"circuit":1}),
            "body",
            "component_id",
        ),
        (
            json!({"op":"add_wire","circuit":1,"from":[200,-30],"to":[200,30]}),
            "turn_on_wire",
            "wire_id",
        ),
    ] {
        let mut ops = setup();
        ops[2] = obstacle;
        ops.push(direct.clone());
        let err = b.patch(json!(ops), true).unwrap_err();
        let d = &err.details;
        assert_eq!(d["reason"], reason, "{err:?}");
        assert_eq!(d["blockers"][0][id], 3);
        assert_eq!(d["blockers"][0]["point"], d["conflict_point"]);
        assert_eq!(d["blockers"][0]["segment"].as_array().unwrap().len(), 2);
        if reason != "body" {
            assert!(d["blockers"][0]["foreign_net"].is_number());
        }
    }
    let mut far = setup();
    far[1]["position"] = json!([500000, 80]);
    far[2] = direct;
    far[2].as_object_mut().unwrap().remove("route_mode");
    far[2].as_object_mut().unwrap().remove("corner");
    let err = b.patch(json!(far), true).unwrap_err();
    assert_eq!(err.details["reason"], "budget_exhausted", "{err:?}");
    assert_eq!(err.details["search"]["pops_used"], 0);
    assert!(err.details.get("conflict_point").is_none());
}
