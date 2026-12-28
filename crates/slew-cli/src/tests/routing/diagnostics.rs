use super::*;

#[test]
fn normalized_wire_joins_aliases_and_estimated_labels() {
    let mut b = Board::new();
    let reply=b.call("project_patch",json!({"inspect":["diff"],"ops":[
        {"op":"add_component","circuit":1,"kind":"Splitter","position":[300,0]},
        {"op":"add_component","circuit":1,"kind":"PLA ROM","position":[0,0],"properties":{"label":"Logic"}},
        {"op":"add_component","circuit":1,"kind":"PLA ROM","position":[10,0],"properties":{"label":"Other"}},
        {"op":"add_raw_wire","circuit":1,"from":[-20,-10],"to":[20,-10]},
        {"op":"add_raw_wire","circuit":1,"from":[20,-10],"to":[90,-10]},
        {"op":"add_raw_wire","circuit":1,"from":[30,-60],"to":[30,20]},
        {"op":"add_component","circuit":1,"kind":"NOT Gate","position":[500,0],"properties":{"bits":4,"label":"Flip"}}
    ]})).unwrap();
    let ids = &reply["diff"]["circuits"][0]["wire_ids"];
    assert_eq!(ids["4"], reply["changes"][3]["wire_ids"]);
    assert_eq!(ids["5"], ids["4"]);
    assert_eq!(ids["4"].as_array().unwrap().len(), 1);
    let n = b
        .call(
            "project_netlist",
            json!({"include_bits":true,"include_wires":true}),
        )
        .unwrap();
    let sheet = &n["circuits"][0];
    assert_eq!(sheet["aliases"].as_array().unwrap().len(), 4);
    let nets = sheet["nets"].as_array().unwrap();
    let metrics = b
        .call(
            "project_metrics",
            json!({"labels":"estimated","nets":"all","sort":"wire_length"}),
        )
        .unwrap();
    let m = &metrics["circuits"][0];
    assert_eq!(m["nets"][0]["wire_length"], 110);
    let layout = &m["layout"];
    assert_eq!(
        layout["label_overlaps"][0]["a"]["object_kind"],
        "pla_internal"
    );
    assert!(
        !layout["wire_label_collisions"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let items = layout["labels"]["items"].as_array().unwrap();
    let name = items.iter().find(|v| v["label"] == "Flip").unwrap();
    let caption = items
        .iter()
        .find(|v| v["id"] == name["id"] && v["object_kind"] == "width_caption")
        .unwrap();
    assert_eq!(caption["label"], "4 bit");
    assert_ne!(name["bounds"], caption["bounds"]);
    assert_eq!(
        layout["crossing_points"][0]["wires"],
        layout["crossing_points"][0]["wire_ids"]
    );
    let legs = layout["crossing_points"][0]["legs"].as_array().unwrap();
    assert_eq!(legs.len(), 2);
    for leg in legs {
        let net = nets.iter().find(|n| n["net_id"] == leg["net_id"]).unwrap();
        assert_eq!(net["endpoints"], json!([]));
        assert_eq!(net["wires"][0]["id"], leg["wire_id"]);
        assert!(
            m["nets"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["id"] == net["net_id"] && n["crossing_indices"] == json!([0]))
        );
    }
}

#[test]
fn preview_relative_geometry_revision_and_interface_contacts() {
    let mut b = Board::new();
    b.call("project_save", json!({})).unwrap();
    let before = b.snapshot();
    assert_eq!(before["dirty"], false);
    let mut args = json!({"guard":{"source_sha256":before["source_sha256"],"revision":before["revision"]},
        "dry_run":true,"inspect":["check","diff","metrics","netlist"],"ops":[
        {"op":"add_circuit","name":"Child","alias":"child"},
        {"op":"add_component","kind":"Pin","circuit_alias":"child","position":[0,0],"properties":{"label":"A"}},
        {"op":"add_component","kind":"subcircuit","circuit":1,"circuit_target_alias":"child","position":[200,100],"alias":"unit","properties":{"facing":"south"}},
        {"op":"add_component","kind":"NOT Gate","circuit":1,"position":{"x":{"of":{"alias":"unit"},"port":"A","self_port":"in0"},"y":{"of":{"alias":"unit"},"feature":"visual.bottom","delta":41,"snap":"ceil"}},"properties":{"facing":"south"}},
        {"op":"add_raw_wire","circuit":1,"from":{"x":{"of":{"alias":"unit"},"port":0},"y":{"of":{"alias":"unit"},"port":0}},"to":{"x":{"of":{"alias":"unit"},"port":0},"y":-50}}
    ]});
    let dry = b.call("project_patch", args.clone()).unwrap();
    assert_eq!(before, b.snapshot());
    args["dry_run"] = false.into();
    let committed = b.call("project_patch", args.clone()).unwrap();
    for field in ["diff", "check", "metrics", "netlist", "final", "changes"] {
        assert_eq!(dry[field], committed[field]);
    }
    assert_eq!(dry["revision"], before["revision"]);
    assert_eq!(dry["projected_revision"], committed["revision"]);
    assert_eq!(dry["projected_dirty"], committed["dirty"]);
    let stale = b.call("project_patch", args).unwrap_err();
    assert_eq!(stale.details["actual"], committed["revision"]);
    assert_eq!(stale.details["expected"], before["revision"]);
    let s = b
        .call(
            "project_snapshot",
            json!({"circuit":1,"fields":["components"]}),
        )
        .unwrap();
    assert_eq!(s["dirty"], true);
    assert_eq!(s["circuits"].as_array().unwrap().len(), 1);
    assert!(s["circuits"][0].get("wires").is_none());
    let parts = &s["circuits"][0]["components"];
    assert_eq!(
        parts[0]["ports"][0]["position"][0],
        parts[1]["ports"][1]["position"][0]
    );
    assert_eq!(parts[1]["ports"], dry["final"][0]["components"][1]["ports"]);
    let diff=b.patch(json!([{"op":"set_appearance","circuit":2,"width":100,"height":60,"ports":[{"pin":{"label":"A"},"side":"west","offset":20}]}]),true).unwrap();
    assert_eq!(
        diff["diff"]["circuits"][0]["parent_contacts"][0]["component"],
        1
    );
    let e=b.patch(json!([{"op":"move_component","circuit":1,"id":2,"position":{"x":{"of":{"id":1},"feature":"anchor","delta":3},"y":0}}]),false).unwrap_err();
    assert_eq!(e.details["nearest"], json!([200, 210]));
    assert_eq!(e.details["axis"], "x");
    let e = b
        .patch(
            json!([{"op":"move_component","circuit":1,"id":2,"position":[0,4294967296_u64]}]),
            false,
        )
        .unwrap_err();
    assert_eq!(e.details["axis"], "y");
    assert_eq!(e.details["coordinate"], 4294967296_u64);
    assert_eq!(e.details["nearest"], json!([1000000, 1000000]));
}

#[test]
fn rom_pla_and_interface_edits_preserve_unspecified_data() {
    let mut b = Board::new();
    fs::write(b.dir.0.join("data.hex"), "v2.0 raw\n2*0 f\n").unwrap();
    b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"ROM","alias":"rom","position":[0,0],"properties":{"address_bits":3,"bits":4,"contents":[[0,7]]}},
        {"op":"write_rom","circuit":1,"target":{"alias":"rom"},"address":1,"mode":"overlay","hex_path":"data.hex"},
        {"op":"write_rom","circuit":1,"target":{"id":1},"address":2,"mode":"overlay","words":[3]},
        {"op":"add_component","circuit":1,"kind":"PLA ROM","alias":"pla","position":[200,0],"properties":{"inputs":2,"terms":1,"outputs":2,"input_plane":[["inverted","direct"]],"output_plane":[[true,false]]}},
        {"op":"edit_pla","circuit":1,"target":{"alias":"pla"},"cells":[{"plane":"and","row":0,"column":1,"value":"disconnected"},{"plane":"or","row":0,"column":1,"value":true}]},
        {"op":"set_circuit_label","circuit":1,"text":"Unit","font":{"size":15},"up":"south","color":[2,3,4]},
        {"op":"set_circuit_label","circuit":1,"font":{"italic":true}}
    ]),false).unwrap();
    let before = b.snapshot();
    let sheet = &before["circuits"][0];
    assert_eq!(sheet["label"]["font"]["size"], 15);
    assert_eq!(sheet["label"]["text"], "Unit");
    assert_eq!(
        sheet["components"][0]["contents"],
        json!([[0, 7], [1, 0], [2, 3], [3, 15], [4, 7]])
    );
    assert_eq!(
        sheet["components"][1]["input_plane"],
        json!([["inverted", "disconnected"]])
    );
    assert_eq!(
        sheet["components"][1]["output_plane"],
        json!([[true, true]])
    );
    for (address, words) in [(7, json!([1, 2])), (0, json!([0, 16]))] {
        let e=b.patch(json!([{"op":"write_rom","circuit":1,"target":{"id":1},"address":address,"mode":"replace","words":words}]),false).unwrap_err();
        assert_eq!(e.details["word_index"], 1);
        assert_eq!(e.details["capacity"], 8);
    }
    let e=b.patch(json!([{"op":"edit_pla","circuit":1,"target":{"id":2},"cells":[{"plane":"or","row":1,"column":1,"value":true}]}]),false).unwrap_err();
    assert_eq!(e.details["terms"], 1);
    assert_eq!(before, b.snapshot());
}
