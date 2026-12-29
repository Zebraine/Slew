use super::{Board, Value, json};

fn pin(pos: [i32; 2], facing: &str) -> Value {
    json!({"op":"add_component","circuit":1,"kind":"Pin","position":pos,"properties":{"facing":facing}})
}

fn bundle(axis: &str, pitch: i32) -> (Vec<Value>, Value) {
    let mut ops = vec![];
    let mut nets = vec![];
    let vertical = axis == "vertical";
    for i in 0..4 {
        let y = if pitch > 0 { 120 - i * 40 } else { i * 40 };
        if vertical {
            ops.push(pin([0, y], "east"));
            ops.push(pin([400, 200 + y], "west"));
        } else {
            ops.push(pin([y, 0], "south"));
            ops.push(pin([200 + y, 400], "north"));
        }
        nets.push(json!({"endpoints":[{"id":2*i+1,"port":0},{"id":2*i+2,"port":0}]}));
    }
    (
        ops,
        json!({"op":"route_nets","circuit":1,"explain":true,"bundles":[{"axis":axis,"coordinate":150,"pitch":pitch,"mode":"direct","nets":nets}]}),
    )
}

#[test]
fn parallel_lanes_preview_and_commit_in_request_order() {
    for (axis, pitch) in [
        ("horizontal", -10),
        ("vertical", 10),
        ("horizontal", 20),
        ("vertical", -20),
    ] {
        let mut b = Board::new();
        let (mut ops, mut op) = bundle(axis, pitch);
        if pitch > 0 {
            ops.extend([pin([0, 500], "east"), pin([400, 500], "west")]);
            op["nets"] = json!([{"endpoints":[{"id":9,"port":0},{"id":10,"port":0}]}]);
            op["order"] = "optimized".into();
        }
        if pitch == 10 {
            op["bundles"][0].as_object_mut().unwrap().remove("pitch");
        }
        if pitch < 0 {
            op["bundles"][0]["mode"] = "manhattan".into();
        }
        let before = b.snapshot();
        let plan = b
            .call(
                "project_plan",
                json!({"prefix_ops":ops,"op":op,"inspect":["metrics"]}),
            )
            .unwrap();
        assert_eq!(before, b.snapshot());
        ops.push(op);
        let result = b.patch(json!(ops), false).unwrap();
        let change = result["changes"].as_array().unwrap().last().unwrap();
        assert_eq!(change, &plan["proposal"]);
        assert_eq!(change["summary"]["total_crossings"], 0);
        assert_eq!(
            plan["metrics"]["circuits"][0]["layout"]["crossing_points"],
            json!([])
        );
        let offset = usize::from(pitch > 0);
        if offset != 0 {
            assert!(change["nets"][0].get("bundle_index").is_none());
        }
        for i in 0..4 {
            let net = &change["nets"][i + offset];
            let coord = 150 + i as i32 * pitch;
            assert_eq!(net["bundle_index"], 0);
            assert_eq!(net["lane_index"], i);
            assert_eq!(net["lane_coordinate"], coord);
            assert_eq!(
                net["explanation"]["guide"]["trunk"][if axis == "vertical" { "x" } else { "y" }],
                coord
            );
            assert_eq!(net["wires_added"], 3);
        }
    }
}

#[test]
fn bundle_failures_identify_input_lane_and_preserve_atomicity() {
    let mut b = Board::new();
    let (ops, op) = bundle("vertical", 10);
    b.patch(json!(ops), false).unwrap();
    let before = b.snapshot();
    let mut blocked = op.clone();
    blocked["keepouts"] = json!([[[169, 170], [171, 175]]]);
    let e = b.patch(json!([blocked]), false).unwrap_err();
    assert_eq!(e.details["bundle_index"], 0);
    assert_eq!(e.details["lane_index"], 2);
    assert_eq!(e.details["lane_coordinate"], 170);
    assert_eq!(e.details["blockers"][0]["reason"], "keepout");
    assert_eq!(e.details["blockers"][0]["bounds"], blocked["keepouts"][0]);
    for (field, value) in [
        ("style", json!("tunnel")),
        ("trunk", json!({"x":20})),
        ("name", json!("reserved")),
        ("hard_limits", json!({"max_wire_length":10})),
    ] {
        let mut bad = op.clone();
        bad["bundles"][0]["nets"][1][field] = value;
        let e = b.patch(json!([bad]), false).unwrap_err();
        let path = format!("bundles[0].nets[1].{field}");
        assert!(
            e.details["field_path"].as_str().unwrap().starts_with(&path),
            "{e:?}"
        );
        assert_eq!(e.details["lane_index"], 1);
    }
    for (key, v) in [
        ("mode", json!("guided")),
        ("pitch", json!(0)),
        ("pitch", json!(-510)),
        ("pitch", json!(12)),
        ("coordinate", json!(1_000_000)),
        ("coordinate", json!(11)),
        ("corner", Value::Null),
        ("nets", json!([])),
        ("nets", json!(vec![op["bundles"][0]["nets"][0].clone(); 65])),
        ("unknown", json!(1)),
    ] {
        let mut bad = op.clone();
        bad["bundles"][0][key] = v;
        assert!(b.patch(json!([bad]), false).is_err(), "{bad}");
    }
    assert_eq!(b.snapshot(), before);
    let mut guided = op.clone();
    guided["bundles"][0]["nets"][0]["waypoints"] = json!([[60, 120]]);
    guided["bundles"][0]["nets"][0]["taps"] =
        json!([{"endpoint":{"id":2,"port":0},"at":[150,320]}]);
    let reply = b.patch(json!([guided]), false).unwrap();
    assert_eq!(
        reply["changes"][0]["nets"][0]["explanation"]["taps"][0]["at"],
        json!([150, 320])
    );
}

fn label_board() -> Board {
    let mut b = Board::new();
    let mut label = pin([180, 30], "east");
    label["properties"]["label"] = "Control signal".into();
    label["properties"]["label_facing"] = "north".into();
    b.patch(
        json!([pin([0, 0], "east"), pin([320, 0], "west"), label]),
        false,
    )
    .unwrap();
    b
}

fn measured(b: &mut Board) -> Value {
    b.call("project_metrics", json!({"labels":"measured"}))
        .unwrap()["circuits"][0]["layout"]
        .take()
}

#[test]
fn route_and_reroute_use_per_label_world_rectangles() {
    for mode in ["none", "estimated", "measured"] {
        let mut b = label_board();
        let op = json!({"op":"connect_ports","circuit":1,"from":{"id":1,"port":0},"to":{"id":2,"port":0},"avoid_labels":mode});
        let plan = b.call("project_plan", json!({"op":op})).unwrap();
        let result = b.patch(json!([op]), false).unwrap();
        assert_eq!(plan["proposal"], result["changes"][0]);
        assert_eq!(b.service.cache.fonts.get().is_some(), mode == "measured");
        let layout = measured(&mut b);
        assert_eq!(
            layout["wire_label_collisions"].as_array().unwrap().len(),
            usize::from(mode == "none"),
            "{mode} {layout}"
        );
        if mode == "none" {
            b.patch(json!([{"op":"reroute_nets","circuit":1,"components":[{"id":1}],"policy":{"avoid_labels":"measured"}}]),false).unwrap();
            assert_eq!(measured(&mut b)["wire_label_collisions"], json!([]));
        }
    }
    let mut b = label_board();
    let op = json!({"op":"connect_net","circuit":1,"route_mode":"direct","endpoints":[{"id":1,"port":0},{"id":2,"port":0}],"policy":{"avoid_labels":"measured"}});
    let e = b.patch(json!([op]), false).unwrap_err();
    assert_eq!(e.details["blockers"][0]["reason"], "label_keepout");
    assert_eq!(
        e.details["blockers"][0]["bounds"],
        measured(&mut b)["labels"]["items"][0]["bounds"]
    );
    let mut op = op;
    op["avoid_labels"] = "none".into();
    op["policy"]["keepouts"] = json!([[[91, -500], [92, 500]]]);
    op["route_mode"] = "guided".into();
    let e = b.patch(json!([op]), false).unwrap_err();
    assert!(
        e.details["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["reason"] == "keepout")
    );
}

#[test]
fn relative_selector_paths_and_label_aware_layout() {
    let mut b = Board::new();
    let mut a = pin([100, 100], "east");
    a["properties"]["label"] = "Stage control".into();
    a["properties"]["label_facing"] = "north".into();
    let mut c = a.clone();
    c["position"] = json!([300, 300]);
    b.patch(json!([a, c]), false).unwrap();
    let id = b.snapshot()["circuits"][0]["components"][1]["agent_id"].clone();
    let members = json!([{"id":1},{"agent_id":id}]);
    let op = json!({"op":"layout_circuit","circuit":1,"pinned":[{"id":1}],"align":[{"axis":"y","members":members}],"distribute":[{"axis":"x","mode":"gap","spacing":20,"members":members}]});
    let mut bad = op.clone();
    bad["lock_y"] = json!([{"id":2}]);
    let e = b.patch(json!([bad]), false).unwrap_err();
    assert_eq!(e.details["component_ids"], json!([1, 2]));
    for path in [
        "pinned[0]",
        "lock_y[0]",
        "align[0].members[0]",
        "align[0].members[1]",
    ] {
        assert!(
            e.details["selector_paths"]
                .as_array()
                .unwrap()
                .contains(&json!(path)),
            "{e:?}"
        );
    }
    for mode in ["none", "estimated", "measured"] {
        let mut op = op.clone();
        op["avoid_labels"] = mode.into();
        let plan = b.call("project_plan", json!({"op":op})).unwrap();
        let result = b.patch(json!([op]), false).unwrap();
        assert_eq!(plan["proposal"], result["changes"][0]);
        let p = &plan["proposal"]["placements"];
        assert_eq!(p[0]["position"], json!([100, 100]));
        assert_eq!(p[1]["position"][1], 100);
        let layout = measured(&mut b);
        assert_eq!(
            layout["label_overlaps"].as_array().unwrap().len(),
            usize::from(mode == "none"),
            "{mode} {layout}"
        );
    }
    let mut alias = pin([500, 0], "east");
    alias["alias"] = "next".into();
    let plan=b.call("project_plan",json!({"prefix_ops":[alias],"op":{"op":"layout_circuit","circuit":1,"align":[{"axis":"x","edge":"max","members":[{"id":1},{"alias":"next"}]}],"keepouts":[[[0,0],[250,250]]]}})).unwrap();
    let placements = &plan["proposal"]["placements"];
    assert_eq!(placements[0]["bounds"][1][0], placements[2]["bounds"][1][0]);
    for p in placements.as_array().unwrap() {
        assert!(
            p["bounds"][0][1].as_i64().unwrap() > 250 || p["bounds"][0][0].as_i64().unwrap() > 250
        );
    }
}

#[test]
fn strict_relative_and_obstacle_shapes_reject_null_and_invalid_selectors() {
    let mut b = Board::new();
    for field in [
        json!({"align":null}),
        json!({"align":[[]]}),
        json!({"distribute":[{"axis":"y","spacing":15,"members":[{"id":1},{"id":2}]}]}),
        json!({"distribute":[{"axis":"x","mode":null,"spacing":20,"members":[]}]}),
        json!({"align":[{"axis":"z","members":[]}]}),
        json!({"avoid_labels":"exact"}),
        json!({"keepouts":[[[3,2],[1,4]]]}),
        json!({"keepouts":[[[1,2],[2,1000001]]]}),
        json!({"keepouts":[[0,0,10,10]]}),
        json!({"keepouts":null}),
    ] {
        let mut op = json!({"op":"layout_circuit","circuit":1});
        op.as_object_mut()
            .unwrap()
            .extend(field.as_object().unwrap().clone());
        assert!(
            b.patch(
                json!([pin([0, 0], "east"), pin([200, 0], "west"), op]),
                false
            )
            .is_err(),
            "{op}"
        );
    }
    for op in [
        json!({"op":"route_nets","circuit":1}),
        json!({"op":"route_nets","circuit":1,"bundles":[]}),
        json!({"op":"route_nets","circuit":1,"bundles":[[]]}),
        json!({"op":"route_nets","circuit":1,"nets":[{"endpoints":[{"id":1,"port":0},{"id":2,"port":0}]}],"policy":{"keepouts":[[[0,0],[0,-1]]]}}),
    ] {
        assert!(
            b.patch(
                json!([pin([0, 0], "east"), pin([200, 0], "west"), op]),
                false
            )
            .is_err(),
            "{op}"
        );
    }
}

#[test]
fn exhaustive_columns_report_every_unpinned_omission() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]},
        {"op":"add_component","circuit":1,"kind":"Text","position":[0,80],"properties":{"text":"Notes"}},
        {"op":"add_component","circuit":1,"kind":"ROM","position":[300,0],"properties":{"label":"Code"}},
        {"op":"add_component","circuit":1,"kind":"Clock","position":[0,160]}
    ]),false).unwrap();
    let op = json!({"op":"layout_circuit","circuit":1,"text":"keep","columns":[[{"id":1}]],"pinned":[{"id":4}]});
    let error = b.patch(json!([op]), false).unwrap_err();
    assert_eq!(error.details["component_ids"], json!([2, 3]));
    assert_eq!(
        error.details["omitted"],
        json!([{"id":2,"kind":"Text","label":"Notes"},{"id":3,"kind":"ROM","label":"Code"}])
    );
    assert_eq!(
        error.details["hint"],
        "Include every unpinned component in columns, pin them, or use partial_columns."
    );
}
