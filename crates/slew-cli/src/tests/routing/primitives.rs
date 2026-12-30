use super::{Board, Request, Value, fs, json};

fn devices() -> Vec<Value> {
    [
        ("BitSlice", json!({"input_bits":16,"bits":4,"lsb":12})),
        ("ReductionGate",json!({"bits":4,"op":"xnor"})),
        ("ResetPulse",json!({"ticks":65535,"active_high":false})),
        ("LedBar",json!({"bits":12,"bit_order":"lsb_first","active_high":false,
            "on_color":[1,2,3,4],"off_color":[5,6,7,8],"background":[9,10,11,12]})),
        ("Hex Display",json!({"digits":8})),
        ("Breakpoint",json!({"mode":"assert_equal","bits":32,"message":"check","enabled":true})),
        ("Callout",json!({"dx":-100,"dy":50,"elbow":"vh","arrow":"both","label":"Check here","color":[1,2,3,4]})),
    ].into_iter().enumerate().map(|(i,(kind,properties))|
        json!({"op":"add_component","kind":kind,"circuit":1,"position":[0,i*100],"properties":properties})
    ).collect()
}

fn query(board: &mut Board, tool: &str, args: Value) -> Value {
    board
        .service
        .call(Request::from_arguments(tool, args).unwrap())
        .unwrap()
}

#[test]
fn native_devices_share_catalog_geometry_plan_snapshot_and_extraction() {
    let mut board = Board::new();
    let ops = devices();
    let widths = [
        vec![16, 4],
        vec![4, 1],
        vec![1],
        vec![12],
        vec![32],
        vec![32, 32, 1],
        vec![],
    ];
    for (op, widths) in ops.iter().zip(widths) {
        let kind = &op["kind"];
        let props = &op["properties"];
        let catalog = query(&mut board, "component_catalog", json!({"kind":kind}));
        let desc = &catalog["kinds"][0];
        assert_eq!(desc["addable"], true);
        for key in props.as_object().unwrap().keys() {
            assert!(desc["properties"][key].is_object(), "{kind} {key}");
        }
        let args = json!({"kind":kind,"properties":props});
        let geo = query(&mut board, "component_geometry", args.clone());
        let variants = query(&mut board, "geometry_variants", args);
        let all = variants["variants"].as_array().unwrap();
        assert_eq!(
            all.len(),
            if desc["properties"]["label_facing"].is_object() {
                16
            } else if matches!(kind.as_str(), Some("Callout" | "Hex Display")) {
                1
            } else {
                4
            }
        );
        assert_eq!(geo["ports"], all[0]["ports"]);
        assert_eq!(geo["bounds"], all[0]["bounds"]);
        for part in all {
            let ports = part["ports"].as_array().unwrap();
            assert_eq!(ports.len(), widths.len());
            for (p, width) in ports.iter().zip(&widths) {
                assert_eq!(p["bits"], *width);
                assert!(p["side"].is_string());
            }
        }
        if kind == "Callout" {
            assert_eq!(geo["opaque"], false);
            assert_eq!(geo["bounds"], json!([[-100, 0], [0, 50]]));
            assert!(geo["label_bounds"].is_array());
        }
        if kind == "Hex Display" {
            assert_eq!(geo["bounds"], json!([[-15, -60], [305, 0]]));
            assert_eq!(geo["ports"][0]["name"], "value");
        }
    }
    let cut = json!({"op":"extract_subcircuit","circuit":1,"name":"Scope","appearance":{},
        "components":(1..=7).map(|i|json!({"id":i})).collect::<Vec<_>>()});
    let initial = board.snapshot();
    let plan = board
        .call(
            "project_plan",
            json!({"prefix_ops":ops,"op":cut,"inspect":["check"]}),
        )
        .unwrap();
    assert!(
        plan["proposal"]["impacts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["ui_impact"] == "annotation_in_child")
    );
    assert_eq!(initial, board.snapshot());
    board.patch(json!(ops), false).unwrap();
    let snap = board.snapshot();
    let parts = snap["circuits"][0]["components"].as_array().unwrap();
    for (op, part) in ops.iter().zip(parts) {
        for (key, value) in op["properties"].as_object().unwrap() {
            assert_eq!(part[key], *value, "{key}");
        }
    }
    assert_eq!(parts[4]["show_dp"], false);
    assert_eq!(parts[4]["bits"], 4);
    assert_eq!(
        board.call("project_check", json!({})).unwrap()["summary"]["errors"],
        0
    );
    board.call("project_save", json!({})).unwrap();
    let path = board.dir.0.join("board.lrs");
    assert_eq!(&fs::read(&path).unwrap()[..6], b"LRS\0\0\x04");
    board.session = super::super::open(&mut board.service, &path).into();
    assert_eq!(board.snapshot()["circuits"], snap["circuits"]);
    for (properties, ports) in [
        (json!({"digits":8,"show_dp":true}), 2),
        (json!({"digits":1,"show_dp":false}), 1),
        (json!({"digits":1}), 2),
    ] {
        board
            .patch(
                json!([{"op":"update_component","id":5,"properties":properties}]),
                false,
            )
            .unwrap();
        let hex = &board.snapshot()["circuits"][0]["components"][4];
        assert_eq!(hex["ports"].as_array().unwrap().len(), ports);
        if ports == 2 {
            assert_eq!(hex["ports"][1]["bits"], hex["digits"]);
        }
    }
    assert_eq!(
        board.snapshot()["circuits"][0]["components"][4]["ports"][0]["name"],
        "in"
    );
    board.patch(json!([{"op":"reroute_nets","circuit":1,"moves":[{"target":{"id":7},"position":[0,0]}]}]),false).unwrap();
    let moves: Vec<_> = (1..=7)
        .map(|id| json!({"target":{"id":id},"position":[200,id*100]}))
        .collect();
    board
        .patch(
            json!([{"op":"reroute_nets","circuit":1,"moves":moves},cut]),
            false,
        )
        .unwrap();
    assert_eq!(
        board.snapshot()["circuits"][1]["components"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
}

#[test]
fn native_property_failures_leave_session_untouched() {
    let mut b = Board::new();
    b.patch(json!(devices()), false).unwrap();
    let before = b.snapshot();
    for (id, props) in [
        (1, json!({"input_bits":0})),
        (1, json!({"bits":33})),
        (1, json!({"lsb":13})),
        (2, json!({"op":"add"})),
        (2, json!({"bits":0})),
        (3, json!({"ticks":0})),
        (3, json!({"ticks":65536})),
        (3, json!({"active_high":0})),
        (4, json!({"bits":1})),
        (4, json!({"bit_order":"ascending"})),
        (4, json!({"on_color":[0,0,0,256]})),
        (5, json!({"digits":9})),
        (5, json!({"digits":0})),
        (5, json!({"show_dp":1})),
        (6, json!({"mode":"equal"})),
        (6, json!({"bits":33})),
        (6, json!({"message":true})),
        (6, json!({"enabled":null})),
        (7, json!({"dx":0,"dy":0})),
        (7, json!({"dx":10001})),
        (7, json!({"dy":-10001})),
        (7, json!({"arrow":"start"})),
        (7, json!({"elbow":"auto"})),
    ] {
        let err=b.patch(json!([{"op":"update_component","id":3,"properties":{"ticks":1}},{"op":"update_component","id":id,"properties":props}]),false).unwrap_err();
        assert!(
            matches!(err.code, "invalid_property" | "invalid_arguments"),
            "{props}"
        );
    }
    let pos = [-1000000, 0];
    for op in [
        json!({"op":"move_component","id":7,"position":pos}),
        json!({"op":"reroute_nets","circuit":1,"moves":[{"target":{"id":7},"position":pos}]}),
    ] {
        assert_eq!(
            b.patch(json!([op]), false).unwrap_err().code,
            "invalid_property"
        );
    }
    assert_eq!(b.snapshot(), before);
}

#[test]
fn static_labels_report_one_badge_and_all_instrument_captions() {
    let mut b = Board::new();
    b.patch(json!(devices()), false).unwrap();
    for mode in ["estimated", "measured"] {
        let metrics = b
            .call(
                "project_metrics",
                json!({"labels":mode,"text_scope":"static"}),
            )
            .unwrap();
        let items = metrics["circuits"][0]["layout"]["labels"]["items"]
            .as_array()
            .unwrap();
        for kind in [
            "slice_range",
            "reduction_op",
            "actual_caption",
            "expected_caption",
            "enable_caption",
            "callout_badge",
        ] {
            assert_eq!(
                items.iter().filter(|i| i["object_kind"] == kind).count(),
                1,
                "{items:?}"
            );
        }
        assert_eq!(items.iter().filter(|i| i["id"] == 7).count(), 1);
        let badge = items.iter().find(|i| i["id"] == 7).unwrap();
        let geo = query(
            &mut b,
            "component_geometry",
            json!({"kind":"Callout","properties":devices()[6]["properties"],"labels":mode}),
        );
        let local = &geo["captions"][0];
        if mode == "measured" {
            for axis in 0..2 {
                for side in 0..2 {
                    let ink = badge["ink_bounds"][side][axis].as_f64().unwrap();
                    let edge = badge["badge_bounds"][side][axis].as_f64().unwrap();
                    assert!(if side == 0 { edge <= ink } else { edge >= ink });
                    assert_eq!(
                        ink,
                        local["ink_bounds"][side][axis].as_f64().unwrap() + 600. * axis as f64
                    );
                }
            }
        }
    }
}
