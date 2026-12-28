use super::*;

#[test]
fn normalized_wire_joins_aliases_and_estimated_labels() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Splitter","position":[300,0]},
        {"op":"add_component","circuit":1,"kind":"PLA ROM","position":[0,0],"properties":{"label":"Logic"}},
        {"op":"add_component","circuit":1,"kind":"PLA ROM","position":[10,0],"properties":{"label":"Other"}},
        {"op":"add_wire","circuit":1,"from":[-20,-10],"to":[20,-10]},
        {"op":"add_wire","circuit":1,"from":[20,-10],"to":[90,-10]},
        {"op":"add_wire","circuit":1,"from":[30,-60],"to":[30,20]}
    ]),false).unwrap();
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
    let mut args = json!({"expected_sha256":before["source_sha256"],"expected_revision":before["revision"],
        "dry_run":true,"inspect":["check","diff","metrics","netlist"],"ops":[
        {"op":"add_circuit","name":"Child","alias":"child"},
        {"op":"add_component","kind":"Pin","circuit_alias":"child","position":[0,0],"properties":{"label":"A"}},
        {"op":"add_component","kind":"subcircuit","circuit":1,"circuit_target_alias":"child","position":[200,100],"alias":"unit","properties":{"facing":"south"}},
        {"op":"add_component","kind":"NOT Gate","circuit":1,"position":{"x":{"of":{"alias":"unit"},"port":"A","self_port":"in0"},"y":{"of":{"alias":"unit"},"feature":"visual.bottom","delta":41,"snap":"ceil"}},"properties":{"facing":"south"}},
        {"op":"add_wire","circuit":1,"from":{"x":{"of":{"alias":"unit"},"port":0},"y":{"of":{"alias":"unit"},"port":0}},"to":{"x":{"of":{"alias":"unit"},"port":0},"y":-50}}
    ]});
    let dry = b.call("project_patch", args.clone()).unwrap();
    assert_eq!(before, b.snapshot());
    args["dry_run"] = false.into();
    let committed = b.call("project_patch", args.clone()).unwrap();
    for field in [
        "diff", "check", "metrics", "netlist", "final", "changes", "revision",
    ] {
        assert_eq!(dry[field], committed[field]);
    }
    let stale = b.call("project_patch", args).unwrap_err();
    assert_eq!(stale.details["actual_revision"], committed["revision"]);
    assert_eq!(stale.details["expected_revision"], before["revision"]);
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
}
