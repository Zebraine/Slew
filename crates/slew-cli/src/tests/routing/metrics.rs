use super::{Board, Value, json};
use crate::Request;

fn ranked_board() -> Board {
    let mut b = Board::new();
    let mut ops = vec![
        json!({"op":"add_circuit","name":"Empty"}),
        json!({"op":"add_component","circuit":1,"kind":"Pin","position":[-100,0]}),
        json!({"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[150,0]}),
        json!({"op":"add_raw_wire","circuit":1,"from":[150,0],"to":[150,20]}),
        json!({"op":"add_raw_wire","circuit":1,"from":[150,20],"to":[0,20]}),
        json!({"op":"add_raw_wire","circuit":1,"from":[0,60],"to":[320,60]}),
        json!({"op":"add_raw_wire","circuit":1,"from":[100,-10],"to":[100,200]}),
    ];
    for y in (80..200).step_by(10) {
        ops.push(json!({"op":"add_raw_wire","circuit":1,"from":[0,y],"to":[120,y]}));
    }
    b.patch(ops.into(), false).unwrap();
    b
}

#[test]
fn w7_ranking_includes_isolated_nets_and_both_crossing_legs() {
    let mut b = ranked_board();
    let full = b.call("project_metrics", json!({})).unwrap();
    assert_eq!(full["query"], json!({"nets":"all","sort":"wire_length"}));
    let empty = &full["circuits"][1];
    assert_eq!(empty["nets_total"], 0);
    assert_eq!(empty["nets"], json!([]));
    assert!(empty.get("next_cursor").is_none());
    let sheet = &full["circuits"][0];
    let nets = sheet["nets"].as_array().unwrap();
    assert_eq!(sheet["nets_total"], 16);
    assert_eq!(nets.len(), 16);
    assert_eq!(sheet["top_longest_nets"], json!(&nets[..10]));
    assert_eq!(nets[0]["span"], 320);
    assert_eq!(nets[1]["wire_length"], 320);
    assert_eq!(nets[1]["span"], 170);
    assert_eq!(nets[2]["span"], 210);
    assert_eq!(nets[15]["fanout"], 1);
    assert_eq!(nets[15]["crossing_indices"], json!([]));
    assert!(
        nets[3..15]
            .windows(2)
            .all(|n| n[0]["id"].as_u64() < n[1]["id"].as_u64())
    );
    let points = sheet["layout"]["crossing_points"].as_array().unwrap();
    assert_eq!(points.len(), 15);
    for (i, point) in points.iter().enumerate() {
        assert_eq!(point["wires"], point["wire_ids"]);
        let legs = point["legs"].as_array().unwrap();
        assert_eq!(legs.len(), 2);
        for (j, leg) in legs.iter().enumerate() {
            assert_eq!(leg["wire_id"], point["wire_ids"][j]);
            let net = nets.iter().find(|n| n["id"] == leg["net_id"]).unwrap();
            assert!(
                net["crossing_indices"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(i))
            );
            assert_eq!(
                net["crossings"],
                net["crossing_indices"].as_array().unwrap().len()
            );
        }
    }
    let top = b
        .call("project_metrics", json!({"sort":"span","nets":"top10"}))
        .unwrap();
    assert_eq!(top["query"], json!({"nets":"top10","sort":"span"}));
    let top = &top["circuits"][0];
    assert_eq!(top["nets_total"], 10);
    assert_eq!(top["nets"], top["top_longest_nets"]);
    assert_eq!(top["nets"][1], nets[2]);
    assert_eq!(top["nets"][2], nets[1]);
    assert_eq!(top["layout"], sheet["layout"]);
    assert!(b.service.cache.fonts.get().is_none());
}

#[test]
fn w7_cursor_is_bound_to_ranked_sheet_query_and_revision() {
    let mut b = ranked_board();
    for selection in ["all", "top10"] {
        let full = b
            .call("project_metrics", json!({"nets":selection}))
            .unwrap();
        let full = &full["circuits"][0];
        let mut args = json!({"net_limit":3,"nets":selection});
        let mut rows = vec![];
        loop {
            let result = b.call("project_metrics", args.clone()).unwrap();
            assert_eq!(result, b.call("project_metrics", args.clone()).unwrap());
            let sheet = &result["circuits"][0];
            assert_eq!(sheet["nets_total"], full["nets_total"]);
            assert_eq!(sheet["top_longest_nets"], full["top_longest_nets"]);
            let page = sheet["nets"].as_array().unwrap();
            assert!((1..=3).contains(&page.len()));
            rows.extend_from_slice(page);
            let Some(next) = sheet.get("next_cursor") else {
                break;
            };
            assert!(next.is_string());
            args["net_cursor"] = next.clone();
            args["circuit"] = sheet["agent_id"].clone();
        }
        assert_eq!(rows, *full["nets"].as_array().unwrap());
    }
    let first = b.call("project_metrics", json!({"net_limit":2})).unwrap();
    let token = first["circuits"][0]["next_cursor"].as_str().unwrap();
    let suffix = token.split_once('.').unwrap().1;
    for mut args in [
        json!({}),
        json!({"circuit":2}),
        json!({"circuit":1,"nets":"top10"}),
        json!({"circuit":1,"sort":"span"}),
        json!({"circuit":1,"labels":"estimated"}),
        json!({"circuit":1,"net_cursor":format!("3.{suffix}")}),
        json!({"circuit":1,"net_cursor":format!("0.{suffix}")}),
        json!({"circuit":1,"net_cursor":format!("10.{suffix}")}),
        json!({"circuit":1,"net_cursor":format!("{token}x")}),
        json!({"circuit":1,"net_cursor":"invalid"}),
    ] {
        if args.get("net_cursor").is_none() {
            args["net_cursor"] = token.into();
        }
        let error = b.call("project_metrics", args.clone()).unwrap_err();
        assert_eq!(error.code, "invalid_arguments", "{args}");
        assert!(error.message.contains("net_cursor"));
    }
    let continuation = json!({"circuit":1,"net_cursor":token});
    let rest = b.call("project_metrics", continuation.clone()).unwrap();
    assert_eq!(rest["query"]["net_limit"], 4096);
    assert_eq!(rest["circuits"][0]["nets"].as_array().unwrap().len(), 14);
    b.patch(
        json!([{"op":"add_component","circuit":2,"kind":"Text","position":[0,0]}]),
        false,
    )
    .unwrap();
    assert_eq!(
        b.call("project_metrics", continuation).unwrap_err().code,
        "invalid_arguments"
    );
}

#[test]
fn w7_plan_and_patch_use_normalized_candidate_metrics() {
    let mut b = Board::new();
    let mut ops = vec![
        json!({"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[100,0]}),
        json!({"op":"add_raw_wire","circuit":1,"from":[100,0],"to":[200,0]}),
    ];
    let op = json!({"op":"reset_appearance","circuit":1});
    let before = b.snapshot();
    let plan = b
        .call(
            "project_plan",
            json!({"prefix_ops":ops,"op":op,"inspect":["metrics","check"]}),
        )
        .unwrap();
    ops.push(op);
    let dry = b
        .call(
            "project_patch",
            json!({"ops":ops,"inspect":["metrics"],"dry_run":true}),
        )
        .unwrap();
    assert_eq!(before, b.snapshot());
    let committed = b
        .call("project_patch", json!({"ops":ops,"inspect":["metrics"]}))
        .unwrap();
    let actual = b.call("project_metrics", json!({})).unwrap();
    for result in [plan, dry, committed] {
        assert_eq!(result["metrics"], actual);
    }
    assert_eq!(actual["circuits"][0]["wires"], 1);
    assert_eq!(actual["circuits"][0]["nets"][0]["wire_length"], 200);
    assert_eq!(actual["query"], json!({"nets":"all","sort":"wire_length"}));
}

fn item(sheet: &Value, id: usize) -> &Value {
    sheet["layout"]["labels"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == id)
        .unwrap()
}

#[test]
fn w7_measures_static_ink_and_clips_world_intersections() {
    let mut b = Board::new();
    let text = "WWWWWWWW\n总线标签";
    let props = json!({"text":text,"font":{"size":24,"italic":true,"bold":true}});
    let pin = json!({"label":"信号引脚","label_facing":"east"});
    b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Text","position":[100,100],"properties":props},
        {"op":"add_component","circuit":1,"kind":"Text","position":[110,100],"properties":props},
        {"op":"add_component","circuit":1,"kind":"Text","position":[-500,100],"properties":{"text":"iiiiiiii","font":{"size":24}}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[-200,200],"properties":pin},
        {"op":"add_raw_wire","circuit":1,"from":[0,120],"to":[500,120]}
    ]),false).unwrap();
    let estimated = b
        .call("project_metrics", json!({"labels":"estimated"}))
        .unwrap();
    let est = &estimated["circuits"][0];
    assert_eq!(est["layout"]["labels"]["source"], "core_estimate");
    assert_eq!(est["layout"]["labels"]["host_font_dependent"], false);
    assert!(b.service.cache.fonts.get().is_none());
    let args = json!({"labels":"measured"});
    let measured = b.call("project_metrics", args.clone()).unwrap();
    assert_eq!(measured["query"]["labels"], "measured");
    let sheet = &measured["circuits"][0];
    let layout = &sheet["layout"];
    let report = &layout["labels"];
    assert_eq!(report["space"], "world");
    assert_eq!(report["source"], "renderer_measured");
    assert_eq!(report["host_font_dependent"], true);
    assert_eq!(report["scale"], 1.);
    assert!(
        report["excluded"]
            .as_array()
            .unwrap()
            .contains(&json!("runtime_values"))
    );
    assert!(!report["resolved_fonts"].as_array().unwrap().is_empty());
    assert_eq!(report["items"].as_array().unwrap().len(), 4);
    assert_eq!(item(sheet, 1)["object_kind"], "text");
    assert_eq!(item(sheet, 1)["label"], text);
    for id in [1, 3, 4] {
        assert_ne!(item(sheet, id)["bounds"], item(est, id)["bounds"]);
    }
    let width =
        |v: &Value| v["bounds"][1][0].as_i64().unwrap() - v["bounds"][0][0].as_i64().unwrap();
    assert!(width(item(sheet, 1)) > width(item(est, 1)));
    assert!(width(item(sheet, 3)) < width(item(est, 3)));
    let overlap = &layout["label_overlaps"][0];
    assert_eq!(overlap["a"]["id"], 1);
    assert_eq!(overlap["b"]["id"], 2);
    assert_eq!(
        overlap["bounds"],
        json!([item(sheet, 2)["bounds"][0], item(sheet, 1)["bounds"][1]])
    );
    let collision = &layout["wire_label_collisions"][0];
    for finding in [overlap, collision] {
        assert_eq!(finding["source"], "renderer_measured");
        assert_eq!(finding["space"], "world");
    }
    assert_eq!(collision["owner"], *item(sheet, 1));
    assert_eq!(
        collision["from"],
        json!([item(sheet, 1)["bounds"][0][0], 120])
    );
    assert_eq!(
        collision["to"],
        json!([item(sheet, 1)["bounds"][1][0], 120])
    );
    for (kind, properties, id, x, y) in [("Text", props, 1, 100, 100), ("Pin", pin, 4, -200, 200)] {
        let mut request = json!({"kind":kind,"properties":properties});
        let base = b
            .service
            .call(Request::from_arguments("component_geometry", request.clone()).unwrap())
            .unwrap();
        request["labels"] = "measured".into();
        let geometry = b
            .service
            .call(Request::from_arguments("component_geometry", request).unwrap())
            .unwrap();
        assert_eq!(base["label_source"], "core_estimate");
        assert_eq!(geometry["label_source"], "renderer_measured");
        for key in ["bounds", "ports"] {
            assert_eq!(base[key], geometry[key]);
        }
        for corner in 0..2 {
            for (axis, delta) in [x, y].into_iter().enumerate() {
                let value = geometry["label_bounds"][corner][axis].as_i64().unwrap();
                assert_eq!(value + delta, item(sheet, id)["bounds"][corner][axis]);
                let body = geometry["bounds"][corner][axis].as_i64().unwrap();
                assert_eq!(
                    geometry["visual_bounds"][corner][axis],
                    if corner == 0 {
                        body.min(value)
                    } else {
                        body.max(value)
                    }
                );
            }
        }
    }
    let inventory = b.service.cache.fonts.get().unwrap().families();
    b.call("simulation_open", json!({})).unwrap();
    b.call("simulation_set_input", json!({"id":4,"value":1}))
        .unwrap();
    assert_eq!(measured, b.call("project_metrics", args).unwrap());
    assert!(std::sync::Arc::ptr_eq(
        &inventory,
        &b.service.cache.fonts.get().unwrap().families()
    ));
}

#[test]
fn width_captions_clear_control_and_carry_exits_in_both_modes() {
    let mut b = Board::new();
    let mut ops = Vec::new();
    for (i, kind) in ["Register", "Multiplexer", "RAM", "Adder"]
        .iter()
        .enumerate()
    {
        let mut properties = json!({"bits":32});
        if matches!(*kind, "Register" | "RAM") {
            properties["label"] = "Word".into();
        }
        ops.push(
            json!({"op":"add_component","kind":kind,"position":[i*300,0],"circuit":1,
            "properties":properties}),
        );
    }
    for (x, y) in [
        (-20, 20),
        (-10, 20),
        (280, 20),
        (510, 40),
        (530, 40),
        (550, 40),
        (880, 20),
    ] {
        ops.push(json!({"op":"add_raw_wire","circuit":1,"from":[x,y],"to":[x,120]}));
    }
    b.patch(ops.into(), false).unwrap();
    for mode in ["estimated", "measured"] {
        let r = b.call("project_metrics", json!({"labels":mode})).unwrap();
        let layout = &r["circuits"][0]["layout"];
        assert_eq!(layout["wire_label_collisions"], json!([]));
        assert_eq!(layout["label_overlaps"], json!([]));
        let captions = layout["labels"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["object_kind"] == "width_caption")
            .collect::<Vec<_>>();
        assert_eq!(captions.len(), 4);
        assert!(
            captions
                .iter()
                .all(|v| v["bounds"][1][1].as_i64().unwrap() < -20)
        );
    }
}

#[test]
fn wire_label_relations_follow_the_net_beyond_the_endpoint_segment() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_component","kind":"NOT Gate","position":[0,0],"circuit":1,"properties":{"bits":32,"label":"Flip"}},
        {"op":"add_component","kind":"NOT Gate","position":[200,0],"circuit":1,"properties":{"bits":32}},
        {"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[-10,0]},
        {"op":"add_raw_wire","circuit":1,"from":[-10,-100],"to":[-10,100]},
        {"op":"add_raw_wire","circuit":1,"from":[190,10],"to":[190,100]}
    ]),false).unwrap();
    for mode in ["estimated", "measured"] {
        let r = b.call("project_metrics", json!({"labels":mode})).unwrap();
        let layout = &r["circuits"][0]["layout"];
        let mut relations: Vec<_> = layout["wire_label_collisions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["relation"].as_str().unwrap())
            .collect();
        relations.sort();
        assert_eq!(relations, ["self_label", "self_width_caption", "unrelated"]);
        assert_eq!(layout["self_width_caption_collisions"], 1);
        assert_eq!(layout["unrelated_wire_label_collisions"], 1);
    }
}
