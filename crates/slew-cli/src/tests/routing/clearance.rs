use super::*;

fn endpoints() -> Value {
    json!([{"id":1,"port":0},{"id":2,"port":0}])
}

#[test]
fn normalized_spurs_are_operation_local_and_rejected_atomically() {
    let mut board = Board::new();
    board.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[200,0],"properties":{"output":true,"facing":"south"}},
        {"op":"add_raw_wire","circuit":1,"from":[0,300],"to":[20,300]}
    ]), false).unwrap();
    let before = board.snapshot();
    let ports = endpoints();
    let guide = json!({"endpoints":ports,"trunk":{"x":290},"route_mode":"direct"});
    let pair = json!({"op":"connect_ports","circuit":1,"from":ports[0],"to":ports[1],"trunk":{"x":290},"route_mode":"direct"});
    let net = json!({"op":"connect_net","circuit":1,"endpoints":ports,"trunk":{"x":290},"route_mode":"direct"});
    let batch = json!({"op":"route_nets","circuit":1,"nets":[guide]});
    for mut op in [pair.clone(), net, batch.clone()] {
        let report = board.patch(json!([op]), true).unwrap();
        let change = &report["changes"][0];
        let new = &change["new_dangling_ends"];
        assert_eq!(change["dangling_ends_added"], 1);
        assert_eq!(new.as_array().unwrap().len(), 1);
        assert_eq!(new[0]["point"], json!([290, 0]));
        assert!(
            change["wires"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["id"] == new[0]["wire_id"] && w["to"] == new[0]["point"])
        );
        if op["op"] == "route_nets" {
            assert_eq!(change["summary"]["dangling_ends_added"], 1);
            assert_eq!(change["nets"][0]["new_dangling_ends"], *new);
            op["nets"][0]["forbid_dangling"] = true.into();
        } else if op["op"] == "connect_net" {
            op["policy"] = json!({"forbid_dangling":true});
        } else {
            op["forbid_dangling"] = true.into();
        }
        let err = board.patch(json!([op]), false).unwrap_err();
        assert_eq!(err.code, "route_blocked");
        assert_eq!(err.details["reason"], "dangling_wire_end");
        assert_eq!(err.details["dangling_ends"], *new);
        assert_eq!(err.details["suggested_trunk"], json!({"x":190}));
        assert_eq!(board.snapshot(), before);
    }
    let mut allowed = batch;
    allowed["forbid_dangling"] = true.into();
    allowed["nets"][0]["forbid_dangling"] = false.into();
    assert!(board.patch(json!([allowed]), true).is_ok());
    let mut clamped = pair;
    clamped["trunk"] = json!({"x":190});
    clamped["forbid_dangling"] = true.into();
    let clean = board.patch(json!([clamped]), false).unwrap();
    assert_eq!(clean["changes"][0]["new_dangling_ends"], json!([]));
    assert_eq!(clean["changes"][0]["dangling_ends_added"], 0);

    let mut reroute = json!({"op":"reroute_nets","circuit":1,"endpoints":[ports[0]],
        "net_overrides":[{"endpoint":ports[1],"route_mode":"direct","trunk":{"x":290}}]});
    let change = board.patch(json!([reroute]), true).unwrap();
    assert_eq!(
        change["changes"][0]["nets"][0]["new_dangling_ends"][0]["point"],
        json!([290, 0])
    );
    reroute["forbid_dangling"] = true.into();
    let err = board.patch(json!([reroute]), false).unwrap_err();
    assert_eq!(err.details["reason"], "dangling_wire_end");
    assert_eq!(err.details["field_path"], "net_overrides[0].trunk");
}

#[test]
fn tunnel_failure_identifies_the_requested_port_and_all_immediate_obstructions() {
    let mut b = Board::new();
    let mut ops = vec![
        json!({"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]}),
        json!({"op":"add_component","circuit":1,"kind":"Pin","position":[200,0]}),
    ];
    for (a, z) in [([10, 0], [30, 0]), ([0, -10], [0, -50]), ([0, 10], [0, 50])] {
        ops.push(json!({"op":"add_raw_wire","circuit":1,"from":a,"to":z}));
    }
    ops.push(json!({"op":"connect_net","circuit":1,"endpoints":endpoints(),"style":"tunnel","policy":{"tunnel_policy":"explicit"},"allow_reverse":false}));
    let err = b.patch(json!(ops), false).unwrap_err();
    assert_eq!(err.code, "route_blocked", "{err:?}");
    let stub = &err.details["stub"];
    let summary = &err.details["blocker_summary"];
    assert_eq!(summary["top_components"][0]["component_id"], 1);
    assert_eq!(summary["blocked_port_directions"], json!(["east"]));
    assert_eq!(stub["component"], 1);
    assert_eq!(stub["port"], 0);
    assert_eq!(stub["point"], json!([0, 0]));
    assert_eq!(stub["free_directions"], json!([]));
    for side in ["east", "south", "north"] {
        assert_eq!(stub["directions"][side]["reason"], "foreign_contact");
        assert!(stub["directions"][side]["wire_id"].is_number());
    }
    assert_eq!(stub["directions"]["west"]["reason"], "body");
    assert_eq!(stub["directions"]["west"]["component_id"], 1);
    let frame = serde_json::to_string(&crate::wire_envelope(Err(err.clone()))).unwrap();
    assert!(frame.find("\"stub\"").unwrap() < frame.find("\"attempts\"").unwrap());
    assert_eq!(
        serde_json::from_str::<Value>(&frame).unwrap(),
        crate::envelope(Err(err))
    );
}

#[test]
fn a_fixed_spine_can_be_trimmed_to_its_first_and_last_normalized_taps() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[200,80],"properties":{"facing":"west"}}
    ]), false).unwrap();
    let mut op = json!({"op":"connect_net","circuit":1,"endpoints":endpoints(),
        "route_mode":"direct","trunk":[[100,-40],[100,140]],"forbid_dangling":true});
    let err = b.patch(json!([op]), false).unwrap_err();
    assert_eq!(err.details["reason"], "dangling_wire_end", "{err:?}");
    assert_eq!(err.details["dangling_ends"].as_array().unwrap().len(), 2);
    assert_eq!(err.details["suggested_trunk"], json!([[100, 0], [100, 80]]));
    op["trunk"] = err.details["suggested_trunk"].clone();
    let change = b.patch(json!([op]), false).unwrap();
    assert_eq!(change["changes"][0]["new_dangling_ends"], json!([]));
}

#[test]
fn a_clear_stub_with_a_blocked_label_reports_the_first_longer_offset() {
    let mut b = Board::new();
    let err = b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[200,0]},
        {"op":"add_raw_wire","circuit":1,"from":[0,-10],"to":[0,-50]},
        {"op":"add_raw_wire","circuit":1,"from":[0,10],"to":[0,50]},
        {"op":"add_raw_wire","circuit":1,"from":[40,10],"to":[40,20]},
        {"op":"connect_net","circuit":1,"endpoints":endpoints(),"style":"tunnel","policy":{"tunnel_policy":"explicit"},"allow_reverse":false}
    ]), false).unwrap_err();
    let stub = &err.details["stub"];
    assert_eq!(stub["directions"]["east"], "free", "{err:?}");
    assert_eq!(stub["free_directions"], json!(["east"]));
    assert_eq!(stub["clear_direction"], "east");
    assert_eq!(stub["min_clear_offset"], 50);
}

#[test]
fn truncated_search_keeps_full_ranked_summary_and_neighbor_indices() {
    let mut b = Board::new();
    let err = b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,-100]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,100]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[500,0]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[50,0]},
        {"op":"route_nets","circuit":1,"keepouts":[[[250,-600],[260,600]]],"policy":{"congestion_passes":1},"nets":[
            {"endpoints":endpoints()},
            {"endpoints":[{"id":3,"port":0},{"id":4,"port":0}]}
        ]}
    ]),false).unwrap_err();
    assert_eq!(err.code, "route_blocked", "{err:?}");
    assert_eq!(err.details["truncated"], true);
    let summary = &err.details["blocker_summary"];
    assert_eq!(summary["reason"], "window_exhausted");
    assert_eq!(summary["affected_neighbor_nets"], json!([0]));
    assert_eq!(summary["blocked_port_directions"], json!(["east"]));
    assert!(summary["top_components"][0]["hits"].as_u64().unwrap() > 8);
    let frame = serde_json::to_string(&crate::wire_envelope(Err(err))).unwrap();
    assert!(frame.find("\"blocker_summary\"").unwrap() < frame.find("\"attempts\"").unwrap());
}
