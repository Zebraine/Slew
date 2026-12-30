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

#[test]
fn candidate_metrics_are_scoped_paginated_and_atomic() {
    let mut b = Board::new();
    let before = b.snapshot();
    let prefix = json!([
        {"op":"add_circuit","name":"Candidate"},
        {"op":"add_component","kind":"Pin","circuit":2,"position":[0,0],"properties":{"label":"A"}},
        {"op":"add_component","kind":"Pin","circuit":2,"position":[100,0],"properties":{"facing":"west","output":true}},
        {"op":"add_component","kind":"Splitter","circuit":2,"position":[300,200]}
    ]);
    let op = json!({"op":"connect_ports","circuit":2,"from":{"id":1,"port":0},"to":{"id":2,"port":0},"explain":true});
    let mut ops = prefix.clone();
    ops.as_array_mut().unwrap().push(op.clone());
    let options = json!({"circuit":"Candidate","quality":true,"labels":"measured","text_scope":"static","net_limit":1,"sort":"detour_ratio"});
    let mut plan =
        json!({"op":op,"prefix_ops":prefix,"inspect":["metrics"],"metrics_options":options});
    let mut patch =
        json!({"ops":ops,"inspect":["metrics"],"metrics_options":options,"dry_run":true});
    assert!(b.service.cache.fonts.get().is_none());
    let planned = b.call("project_plan", plan.clone()).unwrap();
    assert!(b.service.cache.fonts.get().is_some());
    let dry = b.call("project_patch", patch.clone()).unwrap();
    assert_eq!(planned["metrics"], dry["metrics"]);
    let sheet = &planned["metrics"]["circuits"][0];
    assert_eq!(sheet["name"], "Candidate");
    assert_eq!(sheet["nets"][0]["detour_ratio"], 1.0);
    assert_eq!(sheet["nets"][0]["endpoint_span"], 100);
    assert_eq!(sheet["eligible_pairs"], 1);
    let mut first = sheet["nets"][0].clone();
    first.as_object_mut().unwrap().remove("crossing_indices");
    assert_eq!(planned["proposal"]["explanation"]["measured"], first);
    let mut next = options.clone();
    next["net_cursor"] = sheet["next_cursor"].clone();
    plan["metrics_options"] = next.clone();
    let continued = b.call("project_plan", plan.clone()).unwrap();
    assert_ne!(continued["metrics"]["circuits"][0]["nets"], sheet["nets"]);
    patch["dry_run"] = false.into();
    for invalid in [
        Value::Null,
        json!([]),
        json!({"unknown_key":true}),
        json!({"quality":1}),
        json!({"circuit":"Missing"}),
        json!({"sort":"wrong"}),
        json!({"nets":"top"}),
        json!({"sort":"bends","quality":false}),
        json!({"labels":"bad"}),
        json!({"labels":"none","text_scope":"static"}),
        json!({"text_scope":"bogus","labels":"estimated"}),
        json!({"net_limit":0}),
        json!({"net_cursor":"bad","circuit":1}),
        json!({"net_limit":null}),
    ] {
        for (tool, request) in [("project_plan", &plan), ("project_patch", &patch)] {
            let mut bad = request.clone();
            bad["metrics_options"] = invalid.clone();
            assert!(b.call(tool, bad).is_err(), "{tool} {invalid}");
        }
    }
    for (tool, mut bad) in [("project_plan", plan), ("project_patch", patch.clone())] {
        bad["inspect"] = json!([]);
        assert!(b.call(tool, bad).is_err());
    }
    assert_eq!(b.snapshot(), before);
    let applied = b.call("project_patch", patch).unwrap();
    let actual = b.call("project_metrics", options).unwrap();
    assert_eq!(applied["metrics"], actual);
    assert_eq!(planned["metrics"], actual);
    assert_eq!(
        continued["metrics"],
        b.call("project_metrics", next).unwrap()
    );
    let mut control = Board::new();
    control.patch(ops, false).unwrap();
    let a = b.snapshot();
    let c = control.snapshot();
    for key in ["revision", "circuits", "main"] {
        assert_eq!(a[key], c[key]);
    }
    let extra = json!([{"op":"add_component","circuit":1,"kind":"Pin","position":[420,420]}]);
    let a = b.patch(extra.clone(), false).unwrap();
    let c = control.patch(extra, false).unwrap();
    assert_eq!(a["changes"], c["changes"]);
}

#[test]
fn quality_ranking_keeps_complete_counts_and_stable_ties() {
    let mut b = ranked_board();
    for sort in [
        "bends",
        "backtracks",
        "forward_backtracks",
        "non_normal_departures",
        "detour_ratio",
        "length_over_span",
    ] {
        let full = b
            .call("project_metrics", json!({"circuit":1,"sort":sort}))
            .unwrap();
        assert_eq!(full["query"]["quality"], true);
        let sheet = &full["circuits"][0];
        let nets = sheet["nets"].as_array().unwrap();
        assert_eq!(sheet["bends"], 2);
        assert_eq!(full["totals"]["bends"], 2);
        for pair in nets.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if a[sort] == b[sort] {
                assert!(a["id"].as_u64() < b["id"].as_u64());
            } else {
                assert!(a[sort].as_f64() > b[sort].as_f64());
            }
        }
        let mut query = json!({"circuit":1,"sort":sort,"net_limit":3,"nets":"top10"});
        let mut rows = vec![];
        loop {
            let page = b.call("project_metrics", query.clone()).unwrap();
            assert_eq!(page["totals"], full["totals"]);
            let item = &page["circuits"][0];
            assert_eq!(item["quality_samples"], sheet["quality_samples"]);
            rows.extend_from_slice(item["nets"].as_array().unwrap());
            let Some(next) = item.get("next_cursor") else {
                break;
            };
            query["net_cursor"] = next.clone();
        }
        assert_eq!(rows, nets[..10]);
    }
}

#[test]
fn splitter_caption_findings_match_unit_scene_and_specific_branch_nets() {
    use slew_editor::{
        Camera, PointF, RectF, Settings, Vec2F,
        bounds::pos,
        drawing::{self, Viewport},
        scene::{CanvasSink, DrawOp},
    };
    use std::collections::BTreeSet;
    let sink = slew_render::SceneSink::new(1.);
    let view = Viewport {
        camera: Camera {
            zoom: 1.,
            offset: Vec2F::ZERO,
        },
        rect: RectF::from_min_size(PointF::ZERO, Vec2F::splat(10000.)),
    };
    let painter = sink.painter(view.rect, &Settings::default());
    for crossing in [false, true] {
        let mut board = splitter_board();
        if crossing {
            // Cross the inline ranges of the east-facing splitter at the origin.
            board
                .patch(
                    json!([
                        {"op":"add_raw_wire","circuit":1,"from":[40,-110],"to":[40,110]}
                    ]),
                    false,
                )
                .unwrap();
        }
        let session = board.session.as_str().unwrap();
        let service = &mut board.service;
        let project = service.sessions[session].project.clone();
        let circuit = &project.main_circuit().circuit;
        let connectivity = circuit.connectivity();
        let request = |mode| {
            Request::from_arguments("project_metrics",json!({"session":session,"circuit":project.main,"labels":mode,"text_scope":"static"})).unwrap()
        };
        let estimated = service.call(request("estimated")).unwrap();
        assert!(service.cache.fonts.get().is_none());
        let measured = service.call(request("measured")).unwrap();
        let layout = &measured["circuits"][0]["layout"];
        let estimated = &estimated["circuits"][0]["layout"];
        assert_eq!(
            !layout["wire_label_collisions"]
                .as_array()
                .unwrap()
                .is_empty(),
            crossing
        );
        for c in &circuit.components {
            drawing::component(&painter, &view, c, false, false, None, None);
            let ops = sink.take();
            let texts = ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text(t) => Some(t),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let mut expected = BTreeSet::new();
            let mut boxes = vec![];
            for (i, kind) in (0..8).map(|i| (i, "branch_caption")).chain(
                (0..8)
                    .filter(|_| {
                        matches!(
                            c.facing,
                            slew_core::Facing::North | slew_core::Facing::South
                        )
                    })
                    .map(|i| (i, "branch_index")),
            ) {
                let find = |l: &Value| {
                    l["labels"]["items"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|t| {
                            t["id"] == c.id && t["branch_index"] == i && t["object_kind"] == kind
                        })
                        .unwrap()
                        .clone()
                };
                let item = find(layout);
                let estimate = find(estimated);
                assert_eq!(item["port_index"], i + 1);
                assert_eq!(item["anchor"], estimate["anchor"]);
                assert_eq!(item["label"], estimate["label"]);
                let op = texts.iter().find(|t| item["label"] == t.text).unwrap();
                let ink = sink.measure(op).ink;
                boxes.push(ink);
                for (point, xy) in [ink.min, ink.max]
                    .into_iter()
                    .zip(item["ink_bounds"].as_array().unwrap())
                {
                    for (j, v) in [point.x, point.y].into_iter().enumerate() {
                        assert!((xy[j].as_f64().unwrap() - f64::from(v)).abs() < 0.001);
                    }
                }
                let net = connectivity
                    .terminals
                    .iter()
                    .find(|t| t.component.id == c.id && t.index == i + 1)
                    .unwrap()
                    .net;
                for (w, &n) in circuit.wires.iter().zip(&connectivity.wire_nets) {
                    let line = RectF::from_points(pos(w.a), pos(w.b));
                    let segment = ink.intersect(line);
                    if line.intersects(ink) && segment.min != segment.max {
                        expected.insert((
                            w.id,
                            i,
                            if n == net {
                                "self_branch_caption"
                            } else {
                                "unrelated"
                            },
                        ));
                    }
                }
            }
            let actual = layout["wire_label_collisions"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v["owner"]["id"] == c.id && v["owner"].get("branch_index").is_some())
                .map(|v| {
                    (
                        v["wire_id"].as_u64().unwrap(),
                        v["owner"]["branch_index"].as_u64().unwrap() as usize,
                        v["relation"].as_str().unwrap(),
                    )
                })
                .collect::<BTreeSet<_>>();
            assert_eq!(actual, expected);
            let overlaps = boxes
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    boxes[i + 1..]
                        .iter()
                        .filter(|b| {
                            let r = a.intersect(**b);
                            r.width() > 0. && r.height() > 0.
                        })
                        .count()
                })
                .sum::<usize>();
            let count = layout["label_overlaps"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| {
                    ["a", "b"]
                        .iter()
                        .all(|k| v[*k]["id"] == c.id && v[*k].get("branch_index").is_some())
                })
                .count();
            assert_eq!(count, overlaps);
            assert_eq!(overlaps, 0);
        }
    }
}

#[test]
fn point_contact_with_a_label_corner_is_clear() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_component","kind":"Text","position":[100,100],"circuit":1,"properties":{"text":"Label","halign":"left","valign":"top"}},
        {"op":"add_raw_wire","circuit":1,"from":[0,100],"to":[100,100]}
    ]),false).unwrap();
    let metrics = b
        .call(
            "project_metrics",
            json!({"labels":"estimated","text_scope":"static"}),
        )
        .unwrap();
    let first = &metrics["circuits"][0]["layout"]["labels"]["items"][0];
    assert_eq!(first["bounds"][0], json!([100, 100]));
    assert_eq!(metrics["totals"]["wire_label_collisions"], 0);
}

#[test]
fn static_interface_pin_text_does_not_inherit_every_port_net() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_circuit","name":"Child"},
        {"op":"add_component","circuit":2,"kind":"Pin","position":[0,0],"properties":{"label":"Enable"}},
        {"op":"add_component","circuit":2,"kind":"Pin","position":[0,60],"properties":{"label":"Clock"}},
        {"op":"set_appearance","circuit":2,"width":100,"height":80,"title":"Cell","ports":[
            {"pin":{"id":1},"position":[0,10]},{"pin":{"id":2},"position":[0,30]}]},
        {"op":"add_component","circuit":1,"kind":"Subcircuit","circuit_id":2,"position":[200,100],"properties":{"facing":"south"}},
        {"op":"add_raw_wire","circuit":1,"from":[190,100],"to":[190,120]},
        {"op":"add_raw_wire","circuit":1,"from":[190,120],"to":[160,120]}
    ]),false).unwrap();
    for mode in ["estimated", "measured"] {
        let doc = b
            .call("project_metrics", json!({"circuit":1,"labels":mode}))
            .unwrap();
        assert_eq!(doc["circuits"][0]["layout"]["labels"]["items"], json!([]));
        let data = b
            .call(
                "project_metrics",
                json!({"circuit":1,"labels":mode,"text_scope":"static"}),
            )
            .unwrap();
        let layout = &data["circuits"][0]["layout"];
        assert_eq!(layout["labels"]["incomplete_kinds"], json!([]));
        let items = layout["labels"]["items"].as_array().unwrap();
        for text in ["Cell", "Enable", "Clock"] {
            assert!(
                items
                    .iter()
                    .any(|l| l["label"] == text && l["object_kind"] == "interface_text")
            );
        }
        assert!(
            layout["wire_label_collisions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["owner"]["label"] == "Clock" && v["relation"] == "unrelated")
        );
    }
}

fn splitter_board() -> Board {
    use slew_core::{Component, Facing, Kind, Point, SplitAppearance};
    let mut board = Board::new();
    let mut ops = vec![];
    for (i, facing) in Facing::ALL.into_iter().enumerate() {
        for (j, appearance) in SplitAppearance::ALL.into_iter().enumerate() {
            let at = Point::new(i as i32 * 500, j as i32 * 500);
            let mut part = Component::new(Kind::Splitter, at);
            part.facing = facing;
            part.splitter.appearance = appearance;
            part.splitter.fanout = 8;
            part.bits = 32;
            part.splitter.distribute(32, false);
            ops.push(json!({"op":"add_component","circuit":1,"kind":"Splitter","position":[at.x,at.y],"properties":{"input_bits":32,"fanout":8,"facing":facing,"appearance":appearance}}));
            for (k, p) in part.ports().into_iter().enumerate() {
                let end = p + part.port_side(k).unwrap().transform(Point::new(100, 0));
                ops.push(
                    json!({"op":"add_raw_wire","circuit":1,"from":[p.x,p.y],"to":[end.x,end.y]}),
                );
            }
        }
    }
    board.patch(ops.into(), false).unwrap();
    board
}

#[test]
fn splitter_straight_escape_lanes_clear_inline_and_external_ranges() {
    let mut board = splitter_board();
    for mode in ["estimated", "measured"] {
        let metrics = board
            .call(
                "project_metrics",
                json!({"labels":mode,"text_scope":"static"}),
            )
            .unwrap();
        let layout = &metrics["circuits"][0]["layout"];
        assert_eq!(layout["labels"]["items"].as_array().unwrap().len(), 192);
        for key in ["wire_label_collisions", "label_overlaps"] {
            assert_eq!(layout[key], json!([]), "{mode} {key}");
        }
    }
}
