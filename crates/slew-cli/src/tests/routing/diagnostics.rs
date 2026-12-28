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
