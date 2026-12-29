use super::{Board, Value, json};

fn tunneled() -> Board {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_component","kind":"Pin","position":[0,0],"circuit":1,"properties":{"label":"Data"}},
        {"op":"add_component","kind":"Tunnel","position":[100,0],"circuit":1,"properties":{"label":"BUS"}},
        {"op":"add_component","kind":"Tunnel","position":[300,0],"circuit":1,"properties":{"label":"BUS"}},
        {"op":"add_component","kind":"NOT Gate","position":[500,0],"circuit":1,"properties":{"label":"Negate"}},
        {"op":"add_component","kind":"Probe","position":[600,0],"circuit":1,"properties":{"label":"DATA-out"}},
        {"op":"add_component","kind":"Pin","position":[700,0],"circuit":1,"properties":{"label":"Ctrl"}},
        {"op":"add_raw_wire","from":[0,0],"to":[100,0],"circuit":1},
        {"op":"add_raw_wire","from":[300,0],"to":[480,0],"circuit":1},
        {"op":"add_raw_wire","from":[500,0],"to":[600,0],"circuit":1}
    ]),false).unwrap();
    b
}

#[test]
fn compact_projection_matches_full_geometry_and_preserves_defaults() {
    let mut b = tunneled();
    b.patch(json!([
        {"op":"add_circuit","name":"Cell","alias":"cell"},
        {"op":"add_component","kind":"Subcircuit","circuit_target_alias":"cell","position":[800,0],"circuit":1},
        {"op":"add_component","kind":"ROM","position":[900,0],"circuit":1},
        {"op":"add_component","kind":"Joystick","position":[1000,0],"circuit":1}
    ]),false).unwrap();
    let full = b.snapshot();
    let explicit = b
        .call("project_snapshot", json!({"detail":"full"}))
        .unwrap();
    let encoded = serde_json::to_vec(&full).unwrap();
    assert_eq!(encoded, serde_json::to_vec(&explicit).unwrap());
    assert!(full["circuits"][0].get("total_components").is_none());
    let topology = b
        .call("project_snapshot", json!({"detail":"topology"}))
        .unwrap();
    assert!(serde_json::to_vec(&topology).unwrap().len() * 2 < encoded.len());
    for (i, c) in topology["circuits"][0]["components"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let mut expected = full["circuits"][0]["components"][i].clone();
        expected.as_object_mut().unwrap().retain(|k, _| {
            matches!(
                k.as_str(),
                "id" | "agent_id"
                    | "kind"
                    | "position"
                    | "bounds"
                    | "bits"
                    | "facing"
                    | "label"
                    | "circuit_id"
                    | "visual_bounds"
                    | "ports"
            )
        });
        assert_eq!(c, &expected);
    }
    let summary = b
        .call("project_snapshot", json!({"detail":"summary"}))
        .unwrap();
    assert!(serde_json::to_vec(&summary).unwrap().len() * 2 < encoded.len());
    assert_eq!(summary["circuits"][1]["matched_components"], 0);
    let sheet = &summary["circuits"][0];
    assert_eq!(sheet["matched_components"], 9);
    assert_eq!(sheet["matched_wires"], 3);
    assert_eq!(sheet["components"][6]["circuit_id"], 2);
    assert!(sheet["components"][8].get("label").is_none());
    for (i, c) in sheet["components"].as_array().unwrap().iter().enumerate() {
        let mut expected = full["circuits"][0]["components"][i].clone();
        expected.as_object_mut().unwrap().retain(|k, _| {
            matches!(
                k.as_str(),
                "id" | "agent_id"
                    | "kind"
                    | "position"
                    | "bounds"
                    | "bits"
                    | "facing"
                    | "label"
                    | "circuit_id"
            )
        });
        assert_eq!(c, &expected);
    }
}

fn slice(b: &mut Board, args: Value, components: &[u64], wires: &[u64]) {
    let data = b.call("project_snapshot", args).unwrap();
    let sheet = &data["circuits"][0];
    assert_eq!(sheet["total_components"], 6);
    assert_eq!(sheet["total_wires"], 3);
    assert_eq!(sheet["matched_components"], components.len());
    assert_eq!(sheet["matched_wires"], wires.len());
    for (key, ids) in [("components", components), ("wires", wires)] {
        let actual: Vec<_> = sheet[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_u64().unwrap())
            .collect();
        assert_eq!(actual, ids);
    }
}

#[test]
fn snapshot_filters_intersect_inclusive_boxes_and_net_hops() {
    let mut b = tunneled();
    let before = b.snapshot();
    let target = &before["circuits"][0]["components"][0]["agent_id"];
    slice(&mut b, json!({"region":[[-32,16],[-32,16]]}), &[1], &[]);
    slice(
        &mut b,
        json!({"region":[[100,0],[300,0]]}),
        &[2, 3],
        &[7, 8],
    );
    slice(
        &mut b,
        json!({"label_contains":"dAtA"}),
        &[1, 5],
        &[7, 8, 9],
    );
    slice(
        &mut b,
        json!({"kinds":["pin","NOT Gate"]}),
        &[1, 4, 6],
        &[7, 8, 9],
    );
    slice(
        &mut b,
        json!({"circuit":1,"neighborhood":{"targets":[{"agent_id":target}],"hops":0}}),
        &[1],
        &[7, 8],
    );
    slice(
        &mut b,
        json!({"circuit":"main","neighborhood":{"targets":[{"id":1}]}}),
        &[1, 2, 3, 4],
        &[7, 8],
    );
    slice(
        &mut b,
        json!({"circuit":1,"neighborhood":{"targets":[{"id":1}],"hops":1,"include_tunnels":true}}),
        &[1, 2, 3, 4],
        &[7, 8],
    );
    slice(
        &mut b,
        json!({"circuit":1,"neighborhood":{"targets":[{"id":1}],"hops":2}}),
        &[1, 2, 3, 4, 5],
        &[7, 8, 9],
    );
    slice(
        &mut b,
        json!({"circuit":1,"neighborhood":{"targets":[{"id":1}],"hops":8,"include_tunnels":false}}),
        &[1, 2],
        &[7],
    );
    slice(
        &mut b,
        json!({"circuit":1,"detail":"summary","neighborhood":{"targets":[{"id":1},{"id":6}]},"region":[[250,-10],[500,0]],"kinds":["Tunnel"],"label_contains":"us"}),
        &[3],
        &[8],
    );
    let counts = b
        .call(
            "project_snapshot",
            json!({"fields":[],"region":[[100,0],[300,0]]}),
        )
        .unwrap();
    let row = &counts["circuits"][0];
    assert_eq!(row["matched_wires"], 2);
    assert_eq!(row["matched_components"], 2);
    assert!(row.get("components").is_none() && row.get("wires").is_none());
    assert_eq!(b.snapshot(), before);
}

#[test]
fn netlist_keeps_ids_membership_and_aliases_at_slice_boundaries() {
    let mut b = tunneled();
    let full = b
        .call(
            "project_netlist",
            json!({"include_bits":true,"include_wires":true}),
        )
        .unwrap();
    let sheet = &full["circuits"][0];
    assert!(sheet.get("total_nets").is_none());
    let nets = sheet["nets"].as_array().unwrap();
    let target = &nets[0]["endpoints"][0]["agent_id"];
    for (hops, count) in [(0, 1), (1, 2), (4, 2)] {
        let result = b.call("project_netlist",json!({"circuit":1,"components":[{"agent_id":target}],"hops":hops,"include_bits":true,"include_wires":true})).unwrap();
        let row = &result["circuits"][0];
        assert_eq!(row["total_nets"], 3);
        assert_eq!(row["matched_nets"], count);
        assert_eq!(row["nets"], json!(&nets[..count]));
    }
    b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Splitter","position":[200,200],"properties":{"input_bits":2,"fanout":2,"mapping":[0,1]}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,200],"properties":{"bits":2}},
        {"op":"connect_ports","circuit":1,"from":{"id":11,"port":0},"to":{"id":10,"port":0}},
        {"op":"add_component","circuit":1,"kind":"Splitter","position":[500,200]},
        {"op":"add_raw_wire","circuit":1,"from":[100,400],"to":[200,400]}
    ]),false).unwrap();
    let all = b
        .call(
            "project_netlist",
            json!({"include_wires":true,"include_bits":true}),
        )
        .unwrap();
    let all = &all["circuits"][0];
    let scoped = b
        .call(
            "project_netlist",
            json!({"circuit":1,"components":[{"id":11}],"include_wires":true,"include_bits":true}),
        )
        .unwrap();
    let row = &scoped["circuits"][0];
    assert_eq!(row["total_nets"], all["nets"].as_array().unwrap().len());
    assert_eq!(row["matched_nets"], 1);
    let net = &row["nets"][0];
    assert_eq!(net["wires"].as_array().unwrap().len(), 1);
    let id = net["net_id"].as_u64().unwrap();
    assert_eq!(net, &all["nets"][id as usize]);
    let aliases: Vec<_> = all["aliases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| {
            a["members"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["net_id"] == id)
        })
        .collect();
    assert_eq!(aliases.len(), 2);
    assert!(all["aliases"].as_array().unwrap().len() > 2);
    assert_eq!(row["aliases"], json!(aliases));
}

#[test]
fn inspection_queries_reject_invalid_shapes_ranges_and_scope() {
    let mut b = tunneled();
    for args in [
        json!({"detail":null}),
        json!({"detail":"all"}),
        json!({"region":null}),
        json!({"region":[[1,0],[0,1]]}),
        json!({"region":[[1,2],[1,1]]}),
        json!({"region":[[0,0],[1.5,2]]}),
        json!({"kinds":[]}),
        json!({"kinds":["typo"]}),
        json!({"label_contains":""}),
        json!({"label_contains":null}),
        json!({"foo":1}),
        json!({"neighborhood":{"targets":[{"id":1}]}}),
        json!({"circuit":1,"neighborhood":null}),
        json!({"circuit":1,"neighborhood":[[{"id":1}]]}),
        json!({"circuit":1,"neighborhood":{"targets":[]}}),
        json!({"circuit":1,"neighborhood":{"targets":[{"id":1}],"hops":9}}),
        json!({"circuit":1,"neighborhood":{"targets":[{"id":1}],"include_tunnels":null}}),
        json!({"circuit":1,"neighborhood":{"targets":[{"id":1}],"extra":0}}),
        json!({"circuit":1,"neighborhood":{"targets":[{"alias":"a"}]}}),
    ] {
        assert_eq!(
            b.call("project_snapshot", args.clone()).unwrap_err().code,
            "invalid_arguments",
            "{args}"
        );
    }
    for args in [
        json!({"components":[{"id":1}]}),
        json!({"circuit":1,"hops":0}),
        json!({"circuit":1,"components":[]}),
        json!({"circuit":1,"components":null}),
        json!({"circuit":1,"components":[[1]]}),
        json!({"circuit":1,"components":[{"id":null}]}),
        json!({"circuit":1,"components":[{"id":1,"agent_id":"x"}]}),
        json!({"circuit":1,"components":[{"id":1}],"hops":5}),
        json!({"circuit":1,"components":[{"id":1}],"hops":null}),
    ] {
        assert_eq!(
            b.call("project_netlist", args.clone()).unwrap_err().code,
            "invalid_arguments",
            "{args}"
        );
    }
    assert_eq!(
        b.call(
            "project_netlist",
            json!({"circuit":1,"components":[{"id":7}]})
        )
        .unwrap_err()
        .code,
        "invalid_edit"
    );
}

#[test]
fn signal_kind_narrows_duplicate_labels_without_weakening_ambiguity() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[100,0],"properties":{"label":"PC","output":true}},
        {"op":"add_component","circuit":1,"kind":"Tunnel","position":[0,0],"properties":{"label":"PC"}},
        {"op":"add_component","circuit":1,"kind":"Tunnel","position":[200,0],"properties":{"label":"PC"}}
    ]),false).unwrap();
    b.call("simulation_open", json!({})).unwrap();
    for target in [
        json!("PC"),
        json!({"label":"PC"}),
        json!({"label":"PC","kind":"Tunnel"}),
    ] {
        assert_eq!(
            b.call("simulation_state", json!({"watch":[target]}))
                .unwrap_err()
                .code,
            "ambiguous_target"
        );
    }
    let state = b
        .call(
            "simulation_state",
            json!({"watch":[{"label":"PC","kind":"Pin"}]}),
        )
        .unwrap();
    assert_eq!(state["watch"][0]["kind"], "Pin");
    assert_eq!(state["watch"][0]["id"], 1);
    for (kind, code) in [("Missing", "invalid_arguments"), ("ROM", "invalid_target")] {
        assert_eq!(
            b.call(
                "simulation_state",
                json!({"watch":[{"label":"PC","kind":kind}]})
            )
            .unwrap_err()
            .code,
            code
        );
    }
}
