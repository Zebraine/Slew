use super::{Board, Value, fs, json};
use slew_render::headless::{RenderOptions, render_project_png};

fn render(board: &mut Board, mut args: Value) -> Value {
    args["output"] = "frame.png".into();
    args["force"] = true.into();
    let result = board.call("project_render", args).unwrap();
    let png = fs::read(board.dir.0.join("frame.png")).unwrap();
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(result["bytes"], png.len());
    assert_eq!(result["sha256"], crate::digest::sha256(&png));
    assert_eq!(
        result["width"],
        u32::from_be_bytes(png[16..20].try_into().unwrap())
    );
    assert_eq!(
        result["height"],
        u32::from_be_bytes(png[20..24].try_into().unwrap())
    );
    result
}

fn viewport(result: &Value) -> [[f64; 2]; 2] {
    serde_json::from_value(result["world_viewport"].clone()).unwrap()
}

#[test]
fn frame_png_keeps_wire_ink_above_the_fill_and_border() {
    let mut board = Board::new();
    board.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[40,100]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[240,100],"properties":{"output":true,"facing":"west"}},
        {"op":"connect_ports","circuit":1,"from":{"id":1,"port":0},"to":{"id":2,"port":0}}
    ]),false).unwrap();
    // Crop entirely inside the wire stroke at 4x, crossing the left frame edge.
    let wire = json!({"show_grid":false,"viewport":[280,399,240,2],"zoom":4});
    let whole = json!({"show_grid":false,"viewport":[0,0,300,220]});
    let original = render(&mut board, wire.clone());
    let plain = render(&mut board, whole.clone());
    let change = board
        .patch(
            json!([
                {"op":"add_component","circuit":1,"kind":"Frame","position":[80,60],
                    "properties":{"label":"Data","fill_alpha":255}}
            ]),
            false,
        )
        .unwrap();
    let id = &change["changes"][0]["id"];
    let opaque = render(&mut board, whole.clone());
    assert_ne!(opaque["sha256"], plain["sha256"]);
    assert_eq!(render(&mut board, wire)["sha256"], original["sha256"]);
    board
        .patch(
            json!([{"op":"update_component","id":id,"properties":{"fill_alpha":41}}]),
            false,
        )
        .unwrap();
    let tinted = render(&mut board, whole.clone());
    assert_ne!(tinted["sha256"], opaque["sha256"]);
    board
        .patch(
            json!([{"op":"update_component","id":id,"properties":{"label":""}}]),
            false,
        )
        .unwrap();
    assert_ne!(render(&mut board, whole)["sha256"], tinted["sha256"]);
}

#[test]
fn plain_png_is_unchanged_and_focus_unions_component_net_region_and_markers() {
    let mut board = Board::new();
    board.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"properties":{"label":"Wide input","label_facing":"west"}},
        {"op":"add_component","circuit":1,"kind":"Tunnel","position":[100,0],"properties":{"label":"BUS"}},
        {"op":"add_component","circuit":1,"kind":"Tunnel","position":[300,0],"properties":{"label":"BUS"}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[500,0],"properties":{"output":true,"facing":"west"}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[1000,500]},
        {"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[100,0]},
        {"op":"add_raw_wire","circuit":1,"from":[300,0],"to":[500,0]},
        {"op":"add_raw_wire","circuit":1,"from":[400,-100],"to":[400,0]}
    ]), false).unwrap();
    let before = board.snapshot();
    let parts = &before["circuits"][0]["components"];
    let agent = &parts[0]["agent_id"];
    let baseline = render_project_png(
        &board.service.sessions[board.session.as_str().unwrap()].project,
        None,
        &RenderOptions::default(),
    )
    .unwrap();
    let plain = render(&mut board, json!({}));
    for key in [
        "overlay_counts",
        "visible_overlay_counts",
        "omitted_overlays",
        "clipped_captions",
    ] {
        assert!(plain.get(key).is_none());
    }
    assert_eq!(
        fs::read(board.dir.0.join("frame.png")).unwrap(),
        baseline.png
    );
    let component = render(
        &mut board,
        json!({"focus":{"components":[{"agent_id":agent}]},"padding":0}),
    );
    let net = render(
        &mut board,
        json!({"focus":{"endpoints":[{"id":1,"port":"io"}]},"padding":0}),
    );
    let region = render(
        &mut board,
        json!({"focus":{"region":[[-10,10],[60,50]]},"padding":2}),
    );
    let diagnostics = render(
        &mut board,
        json!({"focus":{"diagnostics":true},"overlays":{"layout":["dangling_wire_ends"]},"padding":0}),
    );
    for image in [&component, &net, &region, &diagnostics] {
        let [[x, y], [u, v]] = viewport(image);
        for (key, size) in [("width", u - x), ("height", v - y)] {
            assert_eq!(image[key].as_f64(), Some(size));
            assert!(size < plain[key].as_f64().unwrap(), "{image}");
        }
    }
    let bounds = &parts[0]["visual_bounds"];
    assert!(viewport(&component)[0][0] <= bounds[0][0].as_f64().unwrap());
    assert_eq!(viewport(&component)[1][0], bounds[1][0].as_f64().unwrap());
    assert_eq!(viewport(&net)[0], [viewport(&component)[0][0], -100.]);
    assert_eq!(
        viewport(&net)[1][0],
        parts[3]["bounds"][1][0].as_f64().unwrap()
    );
    assert_eq!(viewport(&region), [[-12., 8.], [62., 52.]]);
    assert_eq!(viewport(&diagnostics), [[394., -106.], [406., -94.]]);
    let union = render(
        &mut board,
        json!({
            "focus":{"components":[{"id":1}],"region":[[0,0],[300,100]],"diagnostics":true},
            "overlays":{"layout":["dangling_wire_ends"]},"padding":0
        }),
    );
    assert_eq!(
        viewport(&union),
        [[viewport(&component)[0][0], -106.], [406., 100.]]
    );
    let selections = json!({"highlight_components":[{"id":1},{"agent_id":agent}],
        "highlight_nets":[{"agent_id":agent,"port":0},{"id":4,"port":0}],
        "highlight_boxes":[{"bounds":[[200,20],[400,60]],"label":"reserve"}]});
    let marked = render(
        &mut board,
        json!({"overlays":selections, "viewport":[-200,-120,800,200]}),
    );
    let original = render(&mut board, json!({"viewport":[-200,-120,800,200]}));
    assert_ne!(original["sha256"], marked["sha256"]);
    let counts = &marked["overlay_counts"];
    assert_eq!(counts["highlight_components"], 1);
    // The branch splits one wire, plus four terminals including both tunnels.
    assert_eq!(counts["highlight_nets"], 8);
    assert_eq!(counts["highlight_boxes"], 1);
    assert_eq!(counts["total"], 10);
    assert_eq!(before, board.snapshot());
}

#[test]
fn layout_marker_counts_match_metrics_in_both_themes_and_label_modes() {
    let mut board = Board::new();
    board.patch(json!([
        {"op":"add_component","circuit":1,"kind":"PLA ROM","position":[0,0],"properties":{"label":"Logic"}},
        {"op":"add_component","circuit":1,"kind":"PLA ROM","position":[10,0],"properties":{"label":"Other"}},
        {"op":"add_raw_wire","circuit":1,"from":[-20,-10],"to":[90,-10]},
        {"op":"add_raw_wire","circuit":1,"from":[30,-60],"to":[30,20]},
        {"op":"add_component","circuit":1,"kind":"NOT Gate","position":[200,50]},
        {"op":"add_raw_wire","circuit":1,"from":[-20,-30],"to":[90,-30]}
    ]),false).unwrap();
    let kinds = [
        "overlapping_components",
        "wire_body_collisions",
        "boundary_hugging_wires",
        "dangling_wire_ends",
        "unconnected_ports",
        "crossing_points",
        "label_overlaps",
        "wire_label_collisions",
    ];
    let frame = [-50, -80, 300, 200];
    for (theme, mode) in [("light", "estimated"), ("dark", "measured")] {
        let metrics = board
            .call("project_metrics", json!({"labels":mode}))
            .unwrap();
        let layout = &metrics["circuits"][0]["layout"];
        let plain = render(&mut board, json!({"theme":theme,"viewport":frame}));
        let mut total = 0;
        for kind in kinds {
            let expected = layout[kind].as_array().unwrap().len();
            assert!(expected > 0, "{kind}: {layout}");
            let mut overlays = json!({"layout":[kind,kind]});
            if mode == "measured" && matches!(kind, "label_overlaps" | "wire_label_collisions") {
                overlays["labels"] = mode.into();
            }
            let result = render(
                &mut board,
                json!({"theme":theme,"viewport":frame,"overlays":overlays}),
            );
            assert_eq!(result["overlay_counts"][kind], expected);
            assert_eq!(result["visible_overlay_counts"], result["overlay_counts"]);
            assert_eq!(result["overlay_counts"]["total"], expected);
            assert_ne!(plain["sha256"], result["sha256"], "{kind}");
            total += expected;
        }
        let all = render(
            &mut board,
            json!({"theme":theme,"viewport":frame,"overlays":{"layout":kinds,"labels":mode}}),
        );
        assert_eq!(all["overlay_counts"]["total"], total);
        assert_eq!(viewport(&plain), viewport(&all));
    }
}

#[test]
fn electrical_marks_local_error_components_and_warning_ports() {
    let mut board = Board::new();
    board.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[100,0],"properties":{"facing":"west"}},
        {"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[100,0]},
        {"op":"add_component","circuit":1,"kind":"NOT Gate","position":[60,80]},
        {"op":"add_circuit","name":"Other","alias":"other"},
        {"op":"add_component","circuit_alias":"other","kind":"NOT Gate","position":[0,0]}
    ]),false).unwrap();
    let plain = render(&mut board, json!({"viewport":[-60,-40,240,180]}));
    let marked = render(
        &mut board,
        json!({"viewport":[-60,-40,240,180],"overlays":{"electrical":true}}),
    );
    assert_ne!(plain["sha256"], marked["sha256"]);
    assert_eq!(marked["overlay_counts"]["electrical_errors"], 2, "{marked}");
    assert_eq!(marked["overlay_counts"]["electrical_warnings"], 1);
    assert_eq!(marked["overlay_counts"]["total"], 3);
    let child = render(
        &mut board,
        json!({"circuit":"Other","focus":{"diagnostics":true},"overlays":{"electrical":true},"padding":0}),
    );
    assert_eq!(child["overlay_counts"]["total"], 1);
    assert_eq!(child["width"], 12);
    assert_eq!(child["height"], 12);
}

#[test]
fn render_rejects_empty_conflicting_and_malformed_sources_without_publishing() {
    let mut board = Board::new();
    for mut args in [
        json!({"appearance":true,"focus":{"region":[[0,0],[10,10]]}}),
        json!({"appearance":true,"overlays":{"electrical":true}}),
        json!({"appearance":true,"inspect_visuals":true}),
        json!({"appearance":true,"show_values":false,"include_simulation":true}),
        json!({"show_values":false}),
        json!({"show_values":false,"include_simulation":false}),
        json!({"show_values":null}),
        json!({"inspect_visuals":null}),
        json!({"overlays":{"electrical":false,"electrical_scope":"hierarchy","layout":["crossing_points"]}}),
        json!({"overlays":{"electrical":true,"electrical_scope":null}}),
        json!({"overlays":{"electrical":true,"electrical_scope":"invalid"}}),
        json!({"viewport":[0,0,10,10],"focus":{"diagnostics":true}}),
        json!({"focus":{}}),
        json!({"focus":null}),
        json!({"focus":[]}),
        json!({"focus":{"diagnostics":false}}),
        json!({"focus":{"diagnostics":true}}),
        json!({"focus":{"diagnostics":true,"region":[[0,0],[10,10]]},"overlays":{"electrical":true}}),
        json!({"focus":{"components":[]}}),
        json!({"focus":{"components":[[1]]}}),
        json!({"focus":{"components":[{"id":1,"alias":"a"}]}}),
        json!({"focus":{"components":[{"alias":"a"}]}}),
        json!({"focus":{"components":[{"id":99}]}}),
        json!({"focus":{"endpoints":[]}}),
        json!({"focus":{"endpoints":[{"label":"X","port":0}]}}),
        json!({"focus":{"endpoints":[{"id":1,"port":null}]}}),
        json!({"focus":{"endpoints":[{"id":1,"port":0,"extra":false}]}}),
        json!({"focus":{"endpoints":[{"id":1,"agent_id":"bad","port":0}]}}),
        json!({"focus":{"region":[[2,2],[1,2]]}}),
        json!({"focus":{"other":true}}),
        json!({"overlays":{}}),
        json!({"overlays":null}),
        json!({"overlays":[]}),
        json!({"overlays":{"electrical":false}}),
        json!({"overlays":{"electrical":null}}),
        json!({"overlays":{"layout":[]}}),
        json!({"overlays":{"layout":["other"]}}),
        json!({"overlays":{"labels":"measured","layout":["unconnected_ports"]}}),
        json!({"overlays":{"labels":"wrong","layout":["label_overlaps"]}}),
        json!({"overlays":{"highlight_components":[]}}),
        json!({"overlays":{"highlight_nets":[]}}),
        json!({"overlays":{"highlight_nets":[{"alias":"A","port":"io"}]}}),
        json!({"overlays":{"highlight_boxes":[]}}),
        json!({"overlays":{"highlight_boxes":[{"bounds":[[0,2],[0,1]]}]}}),
        json!({"overlays":{"highlight_boxes":[{"bounds":[[0,0],[1,1]],"label":null}]}}),
        json!({"overlays":{"highlight_boxes":[{"bounds":[[0,0],[1,1]],"label":"x".repeat(65)}]}}),
        json!({"overlays":{"highlight_boxes":[{"bounds":[[0,0],[1,1]],"extra":"X"}]}}),
        json!({"overlays":{"highlight_boxes":[[[[0,0],[1,1]]]]}}),
        json!({"overlays":{"unexpected":true}}),
    ] {
        args["output"] = "invalid.png".into();
        let err = board.call("project_render", args.clone()).unwrap_err();
        assert_eq!(err.code, "invalid_arguments", "{args}: {err:?}");
    }
    assert!(!board.dir.0.join("invalid.png").exists());
    let blank = render(
        &mut board,
        json!({"overlays":{"layout":["unconnected_ports"]}}),
    );
    assert_eq!(blank["overlay_counts"]["total"], 0);
    board
        .patch(
            json!([
                {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]}
            ]),
            false,
        )
        .unwrap();
    let err = board
        .call(
            "project_render",
            json!({
                "output":"invalid.png","focus":{"endpoints":[{"id":1,"port":"wrong"}]}
            }),
        )
        .unwrap_err();
    assert_eq!(err.code, "invalid_arguments");
    assert_eq!(err.details["available_ports"], json!(["io"]));
}

#[test]
fn b3_cropped_markers_count_partial_shapes_and_cut_off_captions() {
    let mut board = Board::new();
    board
        .patch(
            json!([
                {"op":"add_component","circuit":1,"kind":"Pin","position":[300,0]},
                {"op":"add_raw_wire","circuit":1,"from":[-100,50],"to":[400,50]},
                {"op":"add_raw_wire","circuit":1,"from":[50,-50],"to":[50,150]},
                {"op":"add_raw_wire","circuit":1,"from":[250,-50],"to":[250,150]}
            ]),
            false,
        )
        .unwrap();
    let overlays = json!({"layout":["crossing_points"],"highlight_components":[{"id":1}],
        "highlight_boxes":[{"bounds":[[90,5],[120,30]],"label":"partial badge"},
            {"bounds":[[20,65],[60,90]],"label":"inside"}]});
    let crop = render(
        &mut board,
        json!({"focus":{"region":[[0,0],[100,100]]},"padding":0,
        "overlays":overlays,"scale":1.25,"zoom":2}),
    );
    assert_eq!(viewport(&crop), [[0., 0.], [100., 100.]]);
    assert_eq!(crop["overlay_counts"]["total"], 5);
    let shown = &crop["visible_overlay_counts"];
    assert_eq!(shown["total"], 3);
    assert_eq!(shown["highlight_components"], 0);
    assert_eq!(shown["crossing_points"], 1);
    assert_eq!(shown["highlight_boxes"], 2);
    assert_eq!(crop["omitted_overlays"], 2);
    assert_eq!(crop["clipped_captions"], 1);
    let all = render(
        &mut board,
        json!({"focus":{"diagnostics":true},"overlays":overlays}),
    );
    assert_eq!(all["overlay_counts"], crop["overlay_counts"]);
    assert_eq!(all["visible_overlay_counts"], all["overlay_counts"]);
    assert_eq!(all["omitted_overlays"], 0);
    assert_eq!(all["clipped_captions"], 0);
}

#[test]
fn electrical_scope_uses_main_for_reachable_children_and_badges_empty_views() {
    let mut board = Board::new();
    board.patch(json!([
        {"op":"add_circuit","name":"Child","alias":"child"},
        {"op":"add_component","circuit_alias":"child","kind":"Pin","position":[0,0],"properties":{"label":"A"}},
        {"op":"add_component","circuit":1,"kind":"subcircuit","circuit_target_alias":"child","alias":"cell","position":[200,100]},
        {"op":"add_component","circuit":1,"kind":"Register","properties":{"bits":1},"position":{"x":{"of":{"alias":"cell"},"port":"A"},"y":{"of":{"alias":"cell"},"port":"A"}}},
        {"op":"add_circuit","name":"Detached","alias":"other"},
        {"op":"add_component","circuit_alias":"other","kind":"NOT Gate","position":[0,0]}
    ]),false).unwrap();
    let args = json!({"circuit":"Child","viewport":[300,100,240,120]});
    let plain = render(&mut board, args.clone());
    assert!(plain.get("overlay_electrical_scope").is_none());
    let mut args = args;
    args["overlays"] = json!({"electrical":true});
    let local = render(&mut board, args.clone());
    assert_eq!(local["overlay_electrical_scope"], "definition");
    assert_eq!(local["overlay_counts"]["total"], 0);
    assert_ne!(local["sha256"], plain["sha256"]);
    args["overlays"]["electrical_scope"] = "hierarchy".into();
    let hierarchy = render(&mut board, args.clone());
    assert_eq!(hierarchy["overlay_electrical_scope"], "hierarchy");
    assert_eq!(hierarchy["overlay_counts"]["electrical_warnings"], 1);
    assert_eq!(hierarchy["visible_overlay_counts"]["total"], 0);
    assert_eq!(hierarchy["omitted_overlays"], 1);
    assert_eq!(hierarchy["clipped_captions"], 0);
    assert_ne!(local["sha256"], hierarchy["sha256"]);
    args["circuit"] = "Detached".into();
    assert_eq!(
        render(&mut board, args)["overlay_counts"]["electrical_warnings"],
        1
    );
}

#[test]
fn visual_inspection_uses_unit_scene_text_and_optional_runtime_badges() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"properties":{"bits":8}},
        {"op":"add_component","circuit":1,"kind":"Probe","position":[240,0]},
        {"op":"add_component","circuit":1,"kind":"Text","position":[100,0],"properties":{"text":"Hello"}},
        {"op":"add_component","circuit":1,"kind":"Text","position":[100,0],"properties":{"text":"Hello"}},
        {"op":"add_component","circuit":1,"kind":"Splitter","position":[100,100],"properties":{"facing":"south"}},
        {"op":"add_component","circuit":1,"kind":"Splitter","position":[100,100],"properties":{"facing":"south"}},
        {"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[240,0]}
    ]),false).unwrap();
    b.call("simulation_open", json!({})).unwrap();
    let plain = render(&mut b, json!({}));
    assert!(plain.get("visual_inspection").is_none());
    let shown = render(&mut b, json!({"inspect_visuals":true}));
    assert_eq!(shown["sha256"], plain["sha256"]);
    let hidden = render(&mut b, json!({"inspect_visuals":true,"show_values":false}));
    assert_ne!(hidden["sha256"], plain["sha256"]);
    let on = &shown["visual_inspection"];
    let off = &hidden["visual_inspection"];
    assert_eq!(
        on["text_count"].as_u64().unwrap(),
        off["text_count"].as_u64().unwrap() + 2
    );
    assert_eq!(on["truncated"], false);
    let pairs = on["text_overlaps"].as_array().unwrap();
    for name in ["Hello", "0:0"] {
        assert!(
            pairs
                .iter()
                .any(|pair| pair["a_text"] == name && pair["b_text"] == name)
        );
    }
    let collisions = |v: &Value, text: &str| {
        v["wire_text_collisions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["text"] == text)
    };
    assert!(collisions(on, "00"));
    assert!(!collisions(off, "00"));
    assert!(collisions(off, "00000000"));
    let crop = render(
        &mut b,
        json!({"inspect_visuals":true,"viewport":[40,50,200,120],"zoom":2,
        "overlays":{"electrical":true,"highlight_boxes":[{"bounds":[[10,10],[30,30]],"label":"Extra"}]}}),
    );
    assert_eq!(&crop["visual_inspection"], on);
    assert_eq!(render(&mut b, json!({}))["sha256"], plain["sha256"]);
}

#[test]
fn inspecting_outer_wire_badges_does_not_change_auto_fit() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"properties":{"bits":8}},
        {"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[0,200]}
    ]),false).unwrap();
    b.call("simulation_open", json!({})).unwrap();
    let plain = render(&mut b, json!({}));
    let inspected = render(&mut b, json!({"inspect_visuals":true}));
    assert_eq!(inspected["world_viewport"], plain["world_viewport"]);
    assert_eq!(inspected["sha256"], plain["sha256"]);
    assert_eq!(
        inspected["visual_inspection"]["wire_text_collisions"][0]["text"],
        "00"
    );
}
