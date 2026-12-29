use super::*;

fn endpoints() -> Value {
    json!([{"id":1,"port":0},{"id":2,"port":0}])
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
