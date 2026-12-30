use super::{Board, fs, json};

#[test]
fn frame_stays_in_parent_unless_explicitly_extracted() {
    let mut b = Board::new();
    b.patch(
        json!([
            {"op":"add_component","kind":"Frame","circuit":1,"position":[-100,-100],
                "properties":{"width":800,"height":600,"color":"#12345678"}},
            {"op":"add_component","kind":"NOT Gate","circuit":1,"position":[120,0]}
        ]),
        false,
    )
    .unwrap();
    let layout = b
        .patch(
            json!([{"op":"layout_circuit","circuit":1,"text":"keep"}]),
            true,
        )
        .unwrap();
    let placement = &layout["changes"][0]["placements"][0];
    assert_eq!(placement["reason"], "keep");
    assert_eq!(placement["position"], json!([-100, -100]));
    let plan = b
        .call(
            "project_plan",
            json!({"op":{"op":"auto_partition","circuit":1,"appearance":{},
                "policy":{"subcircuits":{"auto_subcircuits":true}},
                "eligibility":{"include_kinds":["Frame"]}}}),
        )
        .unwrap();
    assert_eq!(
        plan["proposal"]["exclusions"][0]["reason"],
        "explicit_group_required"
    );
    let change = b
        .patch(
            json!([
                {"op":"extract_subcircuit","name":"Cell","appearance":{},"circuit":1,
                    "components":[{"id":2}],"position":[120,0]},
                {"op":"auto_partition","circuit":1,"groups":[{"name":"Notes","appearance":{},
                    "components":[{"id":1}],"position":[400,0]}]}
            ]),
            false,
        )
        .unwrap();
    assert_eq!(
        change["changes"][1]["extracted"][0]["impacts"][0]["ui_impact"],
        "annotation_in_child"
    );
    let frame = &b.snapshot()["circuits"][2]["components"][0];
    assert_eq!(frame["kind"], "Frame");
    assert_eq!(frame["color"], json!([18, 52, 86, 120]));
}

#[test]
fn frame_edits_round_trip_through_native_v3_only() {
    let mut b = Board::new();
    b.patch(
        json!([
            {"op":"add_component","circuit":1,"kind":"Frame","position":[0,0]}
        ]),
        false,
    )
    .unwrap();
    let default = &b.snapshot()["circuits"][0]["components"][0];
    assert_eq!(default["bounds"], json!([[0, 0], [200, 140]]));
    assert_eq!(default["fill_alpha"], 41);
    assert_eq!(default["label"], "");
    assert_eq!(default["color"], json!([23, 88, 203, 255]));
    assert_eq!(
        default["font"],
        json!({"family":"Dialog","size":12,"bold":false,"italic":false})
    );
    b.patch(
        json!([
            {"op":"update_component","circuit":1,"id":1,"properties":{
                "width":10000,"height":20,"label":"Decode • 解码","color":"#102aBC",
                "font":{"family":"Serif","size":255,"bold":true,"italic":true}}},
            {"op":"move_component","circuit":1,"id":1,"position":[990000,-1000000]}
        ]),
        false,
    )
    .unwrap();
    let part = &b.snapshot()["circuits"][0]["components"][0];
    assert_eq!(part["color"], json!([16, 42, 188, 255]));
    assert_eq!(
        part["bounds"],
        json!([[990000, -1000000], [1000000, -999980]])
    );
    let path = b.dir.0.join("board.lrs");
    for (fill, color, channels) in [
        (0, json!([0, 23, 255, 0]), [0, 23, 255, 0]),
        (41, json!([20, 40, 60]), [20, 40, 60, 255]),
        (255, json!("#ffe0127F"), [255, 224, 18, 127]),
    ] {
        b.patch(
            json!([
                {"op":"update_component","id":1,"properties":{"fill_alpha":fill,"color":color}}
            ]),
            false,
        )
        .unwrap();
        let before = &b.snapshot()["circuits"][0]["components"][0];
        assert_eq!(before["fill_alpha"], fill);
        assert_eq!(before["color"], json!(channels));
        assert_eq!(before["label"], "Decode • 解码");
        assert_eq!(
            before["font"],
            json!({"family":"Serif","size":255,"bold":true,"italic":true})
        );
        b.call("project_save", json!({})).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[..6], b"LRS\0\0\x03");
        b.session = super::super::open(&mut b.service, &path).into();
        assert_eq!(b.snapshot()["circuits"][0]["components"][0], *before);
        b.call("project_save", json!({})).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    let error = b
        .call("project_convert", json!({"output":"legacy.circ"}))
        .unwrap_err();
    assert!(error.message.contains("Frame"), "{error:?}");
    assert!(!b.dir.0.join("legacy.circ").exists());
    b.patch(json!([{"op":"remove_component","id":1}]), false)
        .unwrap();
    b.call("project_save", json!({})).unwrap();
    assert_eq!(&fs::read(path).unwrap()[..6], b"LRS\0\0\x01");
}

#[test]
fn frame_rejects_invalid_properties_and_corner_overflow_atomically() {
    let mut b = Board::new();
    b.patch(
        json!([
            {"op":"add_component","circuit":1,"kind":"Frame","position":[999800,999860]}
        ]),
        false,
    )
    .unwrap();
    let before = b.snapshot();
    for props in [
        json!({"width":19}),
        json!({"width":10001}),
        json!({"height":19}),
        json!({"height":10001}),
        json!({"fill_alpha":-1}),
        json!({"fill_alpha":256}),
        json!({"fill_alpha":0.5}),
        json!({"font":{"size":0}}),
        json!({"facing":"south"}),
        json!({"color":[1,2,3,256]}),
        json!({"color":"#12345é"}),
        json!({"color":"#+12345"}),
    ] {
        let error = b
            .patch(
                json!([{"op":"update_component","id":1,"properties":props}]),
                false,
            )
            .unwrap_err();
        assert_eq!(error.code, "invalid_property", "{props}");
        assert_eq!(error.details["op_index"], 0);
    }
    for op in [
        json!({"op":"move_component","id":1,"position":[999810,0]}),
        json!({"op":"add_component","kind":"Frame","circuit":1,"position":[0,999870]}),
        json!({"op":"update_component","id":1,"properties":{"width":201}}),
        json!({"op":"update_component","id":1,"properties":{"height":141}}),
    ] {
        let error = b.patch(json!([op]), false).unwrap_err();
        assert_eq!(error.code, "invalid_edit");
        assert_eq!(error.details["reason"], "out_of_range");
        assert_eq!(error.details["limit"], 1000000);
    }
    assert_eq!(b.snapshot(), before);
}

#[test]
fn frame_allows_routes_inside_and_across_its_edges() {
    let mut b = Board::new();
    b.patch(
        json!([
            {"op":"add_component","kind":"Frame","circuit":1,"position":[-60,-60],
                "properties":{"label":"Logic","width":400,"color":"#1758CB80"}},
            {"op":"add_component","kind":"Pin","circuit":1,"position":[0,0],"alias":"a"},
            {"op":"add_component","kind":"NOT Gate","circuit":1,"position":[150,0],"alias":"g"},
            {"op":"add_component","kind":"Pin","circuit":1,"position":[300,0],"alias":"b",
                "properties":{"output":true,"facing":"west"}},
            {"op":"route_nets","circuit":1,"nets":[
                {"endpoints":[{"alias":"a","port":0},{"alias":"g","port":"in0"}]},
                {"endpoints":[{"alias":"g","port":"out"},{"alias":"b","port":0}]}]}
        ]),
        false,
    )
    .unwrap();
    let wires = b.snapshot()["circuits"][0]["wires"].clone();
    assert_eq!(wires.as_array().unwrap().len(), 2);
    for position in [[-60, -60], [50, -60], [50, 0]] {
        b.patch(
            json!([{"op":"move_component","id":1,"position":position}]),
            false,
        )
        .unwrap();
        assert_eq!(b.snapshot()["circuits"][0]["wires"], wires);
        let check = b.call("project_check", json!({})).unwrap();
        assert_eq!(
            check["summary"],
            json!({"errors":0,"warnings":0}),
            "{check}"
        );
        for mode in ["estimated", "measured"] {
            let metrics = b.call("project_metrics", json!({"labels":mode})).unwrap();
            let layout = &metrics["circuits"][0]["layout"];
            for key in [
                "overlapping_components",
                "wire_body_collisions",
                "boundary_hugging_wires",
                "wire_label_collisions",
            ] {
                assert_eq!(layout[key], json!([]), "{mode} {key} {layout}");
            }
        }
    }
    b.patch(
        json!([{"op":"reroute_nets","circuit":1,"components":[{"id":3}],
        "moves":[{"target":{"id":1},"position":[-60,-60]}]}]),
        false,
    )
    .unwrap();
    let frame = &b.snapshot()["circuits"][0]["components"][0];
    assert_eq!(frame["position"], json!([-60, -60]));
    assert_eq!(frame["color"], json!([23, 88, 203, 128]));
}
