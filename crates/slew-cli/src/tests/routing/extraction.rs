use super::{Board, Path, Value, fs, json};

fn joined(prefix: &Value, op: &Value) -> Value {
    let mut ops = prefix.clone();
    ops.as_array_mut().unwrap().push(op.clone());
    ops
}

#[test]
fn w5_shared_definition_and_overlapping_automatic_origins() {
    let mut b = Board::new();
    let prefix = json!([
        {"op":"add_circuit","name":"Leaf","alias":"leaf"},
        {"op":"add_component","circuit":1,"kind":"subcircuit","circuit_target_alias":"leaf","position":[200,100],"alias":"a"},
        {"op":"add_component","circuit":1,"kind":"subcircuit","circuit_target_alias":"leaf","position":[200,100],"alias":"b"}
    ]);
    let op = json!({"op":"auto_partition","circuit":1,"groups":[
        {"name":"First","components":[{"alias":"a"}],"appearance":{}},
        {"name":"Second","components":[{"alias":"b"}],"appearance":{}}
    ]});
    let plan = b
        .call("project_plan", json!({"prefix_ops":prefix,"op":op}))
        .unwrap();
    let groups = &plan["proposal"]["extracted"];
    assert_ne!(groups[0]["position"], groups[1]["position"]);
    let ops = joined(&prefix, &plan["resolved_op"]);
    let dry = b.patch(ops.clone(), true).unwrap();
    let actual = b.patch(ops, false).unwrap();
    assert_eq!(dry["changes"], actual["changes"]);
    b.call("project_save", json!({})).unwrap();
    let project = slew_file::parse_native(&fs::read(b.dir.0.join("board.lrs")).unwrap()).unwrap();
    assert_eq!(project.circuits.len(), 4);
    for i in 0..2 {
        let change = &actual["changes"][3]["extracted"][i];
        assert_eq!(groups[i]["position"], change["position"]);
        assert_eq!(groups[i]["instance_agent_id"], change["instance_agent_id"]);
        // Local IDs can be reassigned on native load.
        let child = project.named(change["name"].as_str().unwrap()).unwrap();
        assert_eq!(
            child.circuit.components[0].kind,
            slew_core::Kind::Subcircuit(project.named("Leaf").unwrap().id)
        );
    }
}

#[test]
fn w5_approval_checks_rom_bytes_and_revision() {
    let mut b = Board::new();
    let path = b.dir.0.join("image.hex");
    fs::write(&path, "v2.0 raw\n1\n").unwrap();
    let prefix = json!([
        {"op":"add_component","kind":"ROM","circuit":1,"position":[0,0],"alias":"rom"},
        {"op":"write_rom","circuit":1,"address":0,"target":{"alias":"rom"},"mode":"replace","hex_path":"image.hex"}
    ]);
    let op = json!({"op":"extract_subcircuit","name":"Image","appearance":{},"components":[{"alias":"rom"}],"circuit":1});
    let plan = b
        .call("project_plan", json!({"prefix_ops":prefix,"op":op}))
        .unwrap();
    let ops = joined(&prefix, &plan["resolved_op"]);
    fs::write(&path, "v2.0 raw\n01\n").unwrap();
    assert_eq!(b.patch(ops.clone(), false).unwrap_err().code, "conflict");
    fs::write(&path, "v2.0 raw\n1\n").unwrap();
    b.patch(ops.clone(), true).unwrap();
    b.patch(json!([{"op":"add_circuit","name":"Other"}]), false)
        .unwrap();
    let before = b.snapshot();
    assert_eq!(b.patch(ops, false).unwrap_err().code, "conflict");
    assert_eq!(b.snapshot(), before);
}

#[test]
fn w5_atomic_symbol_edits_never_look_ahead() {
    let mut b = Board::new();
    let mut prefix = json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"alias":"a"},
        {"op":"add_component","circuit":1,"kind":"NOT Gate","position":[200,0],"alias":"g"},
        {"op":"connect_ports","circuit":1,"from":{"alias":"a","port":0},"to":{"alias":"g","port":"in0"}},
        {"op":"extract_subcircuit","circuit":1,"name":"Cell","alias":"cell","instance_alias":"instance",
         "position":[140,-20],"components":[{"alias":"g"}],"appearance":{"width":100,"height":60},
         "boundaries":[{"endpoint":{"alias":"a","port":0},"symbol_at":[0,20]}]}
    ]);
    let reference = b.patch(prefix.clone(), true).unwrap();
    let wires = &reference["changes"][3]["wires"];
    assert!(!wires.as_array().unwrap().is_empty());
    for extra in [false, true] {
        if extra {
            prefix
                .as_array_mut()
                .unwrap()
                .push(json!({"op":"add_circuit","name":"Unrelated"}));
        }
        for appearance in [
            json!({"op":"set_appearance","circuit_alias":"cell","replace_artwork":true,"width":100,"height":100}),
            json!({"op":"reset_appearance","circuit_alias":"cell"}),
            json!({"op":"update_appearance","circuit_alias":"cell","bindings":[{"pin":{"label":"in_0"},"position":[0,40]}]}),
        ] {
            let plan = b
                .call("project_plan", json!({"prefix_ops":prefix,"op":appearance}))
                .unwrap();
            let changed = b.patch(joined(&prefix, &appearance), true).unwrap();
            assert_eq!(changed["changes"][3]["wires"], *wires);
            assert_eq!(
                changed["changes"].as_array().unwrap().last().unwrap()["slots"],
                plan["proposal"]["slots"]
            );
        }
    }
}

#[test]
fn w5_joint_plan_reserves_positions_replays_once_and_guards_inputs() {
    let mut b = Board::new();
    let prefix = json!([
        {"op":"add_component","circuit":1,"kind":"NOT Gate","position":[100,0],"alias":"a"},
        {"op":"add_component","circuit":1,"kind":"NOT Gate","position":[400,0],"alias":"b"},
        {"op":"connect_ports","circuit":1,"from":{"alias":"a","port":"out"},"to":{"alias":"b","port":"in0"}}
    ]);
    let mut cut = json!({"op":"auto_partition","circuit":1,"groups":[
        {"name":"Source","components":[{"alias":"a"}],"position":[0,-20],"appearance":{"width":120,"height":60},
         "boundaries":[{"endpoint":{"alias":"b","port":"in0"},"label":"Q","symbol_at":[120,20]}]},
        {"name":"Sink","components":[{"alias":"b"}],"position":[0,-20],"appearance":{"kind":"default"},
         "boundaries":[{"endpoint":{"alias":"a","port":"out"},"label":"D"}]}
    ]});
    let before = b.snapshot();
    let e = b
        .call("project_plan", json!({"prefix_ops":prefix,"op":cut}))
        .unwrap_err();
    assert_eq!(e.code, "placement_blocked");
    assert_eq!(e.details["group_index"], 1);
    assert_eq!(e.details["blockers"][0]["component_id"], 4);
    cut["groups"][1].as_object_mut().unwrap().remove("position");
    let plan = b
        .call("project_plan", json!({"prefix_ops":prefix,"op":cut}))
        .unwrap();
    let replay = &plan["resolved_op"];
    assert_eq!(
        replay["groups"][1]["boundaries"][0]["endpoint"],
        cut["groups"][1]["boundaries"][0]["endpoint"]
    );
    let mut changed = prefix.clone();
    changed[0]["position"] = json!([110, 0]);
    assert_eq!(
        b.patch(joined(&changed, replay), false).unwrap_err().code,
        "conflict"
    );
    for k in 0..5 {
        let mut altered = replay.clone();
        match k {
            0 => {
                altered["groups"].as_array_mut().unwrap().pop();
            }
            1 => altered["groups"].as_array_mut().unwrap().reverse(),
            2 => altered["allow_reverse"] = true.into(),
            3 => altered["groups"][0]["position"] = json!([100, 0]),
            _ => altered["approval"]["session_id"] = "foreign".into(),
        }
        assert_eq!(
            b.patch(joined(&prefix, &altered), false).unwrap_err().code,
            "conflict"
        );
    }
    let request = json!({"ops":joined(&prefix,replay),"inspect":["diff"],"guard":{"revision":plan["base_revision"]}});
    let mut dry = request.clone();
    dry["dry_run"] = true.into();
    let preview = b.call("project_patch", dry).unwrap();
    assert_eq!(b.snapshot(), before);
    let committed = b.call("project_patch", request).unwrap();
    assert_eq!(preview["diff"], committed["diff"]);
    assert_eq!(preview["changes"], committed["changes"]);
    let groups = &committed["changes"][3]["extracted"];
    for i in 0..2 {
        for key in [
            "candidate_ids",
            "moved_components",
            "boundary_pins",
            "boundaries",
            "position",
            "bounds",
            "ports",
            "symbol",
            "slots",
            "instance_id",
            "instance_agent_id",
            "new_circuit_agent_id",
            "budget",
        ] {
            assert_eq!(
                plan["proposal"]["extracted"][i][key], groups[i][key],
                "{key}"
            );
        }
    }
    assert_eq!(
        groups[0]["routing"]["outside"]["nets"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(groups[1]["routing"]["outside"]["nets"], json!([]));
    assert_eq!(
        groups[0]["boundaries"][0]["outside_endpoints"],
        groups[1]["boundaries"][0]["outside_endpoints"]
    );
    assert!(!groups[0]["wires"].as_array().unwrap().is_empty());
    b.call("project_save", json!({})).unwrap();
    let bytes = fs::read(b.dir.0.join("board.lrs")).unwrap();
    let project = slew_file::parse_native(&bytes).unwrap();
    assert_eq!(slew_file::serialize_native(&project).unwrap(), bytes);
    assert_eq!(project.circuits.len(), 3);
}

#[test]
fn w5_port_only_eligibility_and_empty_review() {
    let mut b = Board::new();
    let prefix = json!([
        {"op":"add_component","circuit":1,"kind":"Button","position":[0,0],"alias":"btn"},
        {"op":"add_component","circuit":1,"kind":"LED","position":[200,0]},
        {"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[200,0]},
        {"op":"add_component","circuit":1,"kind":"Text","position":[0,200]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,400]}
    ]);
    let mut op = json!({"op":"auto_partition","circuit":1,"appearance":{"kind":"default"},"policy":{"subcircuits":{"max_external_ports":2}}});
    for appearance in [
        None,
        Some(json!({"kind":"auto"})),
        Some(json!({"kind":"default","width":80})),
    ] {
        let mut invalid = op.clone();
        if let Some(value) = appearance {
            invalid["appearance"] = value;
        } else {
            invalid.as_object_mut().unwrap().remove("appearance");
        }
        assert!(
            b.call("project_plan", json!({"prefix_ops":prefix,"op":invalid}))
                .is_err()
        );
    }
    let plan = b
        .call("project_plan", json!({"prefix_ops":prefix,"op":op}))
        .unwrap();
    assert_eq!(
        plan["proposal"]["limits"],
        json!({"max_external_ports":2,"max_components_per_sheet":128})
    );
    assert!(plan.get("resolved_op").is_none());
    assert_eq!(plan["proposal"]["exclusions"].as_array().unwrap().len(), 4);
    assert_eq!(
        plan["proposal"]["exclusions"][2]["reason"],
        "explicit_group_required"
    );
    for bad in [
        json!({"include_kinds":["Pin"]}),
        json!({"include":[{"id":5}]}),
        json!({"include":[{"alias":"btn"}],"exclude_kinds":["Button"]}),
        json!({"include_kinds":["missing"]}),
    ] {
        op["eligibility"] = bad;
        assert!(
            b.call("project_plan", json!({"prefix_ops":prefix,"op":op}))
                .is_err()
        );
    }
    op["eligibility"] = json!({"include":[{"alias":"btn"}],"include_kinds":["LED","Text"]});
    assert!(b.patch(joined(&prefix, &op), false).is_err());
    let plan = b
        .call("project_plan", json!({"prefix_ops":prefix,"op":op}))
        .unwrap();
    let p = &plan["proposal"];
    assert_eq!(p["inference"]["attempts"][0]["seed"], 1);
    assert_eq!(p["inference"]["weights"][0]["weight"], 513);
    assert_eq!(p["extracted"][0]["candidate_ids"], json!([1, 2]));
    assert_eq!(
        p["extracted"][0]["impacts"][1]["instance_path"],
        json!([6, 2])
    );
    assert_eq!(
        p["extracted"][0]["impacts"][0]["ui_impact"],
        "control_in_child"
    );
    assert_eq!(
        p["extracted"][0]["impacts"][1]["ui_impact"],
        "display_in_child"
    );
    assert_eq!(p["extracted"][0]["boundaries"], json!([]));
    let mut ops = joined(&prefix, &plan["resolved_op"]);
    ops.as_array_mut().unwrap().push(json!({"op":"extract_subcircuit","name":"Notes","appearance":{},"components":[{"id":4}],"circuit":1}));
    let actual = b.patch(ops, false).unwrap();
    assert_eq!(actual["changes"][6]["budget"]["generated_pins"], 0);
    assert_eq!(actual["changes"][5]["limits"], p["limits"]);
}

#[test]
fn w5_named_tunnels_must_move_together() {
    let mut b = Board::new();
    let prefix = json!([
        {"op":"add_component","kind":"Tunnel","circuit":1,"position":[0,100],"properties":{"label":"shared"}},
        {"op":"add_component","kind":"Tunnel","circuit":1,"position":[400,100],"properties":{"label":"shared"}}
    ]);
    let mut op = json!({"op":"auto_partition","circuit":1,"groups":[
        {"name":"First","components":[{"id":1}],"appearance":{}},
        {"name":"Second","components":[{"id":2}],"appearance":{}}
    ]});
    let e = b
        .call("project_plan", json!({"prefix_ops":prefix,"op":op}))
        .unwrap_err();
    assert_eq!(e.details["group_index"], 1);
    assert_eq!(e.details["field_path"], "groups[1].components");
    op["groups"].as_array_mut().unwrap().pop();
    op["groups"][0]["components"] = json!([{"id":1},{"id":2}]);
    let actual = b.patch(joined(&prefix, &op), false).unwrap();
    let child = &actual["changes"][2]["extracted"][0];
    assert_eq!(child["child_after"]["tunnels"], 2);
    assert_eq!(child["boundaries"], json!([]));
}

#[test]
fn w5_plugin_opt_in_and_external_approval() {
    let mut b = Board::new();
    let path = b.dir.0.join("input.wasm");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/input/input.wasm"),
        &path,
    )
    .unwrap();
    b.patch(json!([
        {"op":"add_plugin","circuit":1,"tool":"keyboard","source":{"plugin":"org.slew.input","version":"1.0.0","path":"input.wasm","fallback":""},"position":[200,0]},
        {"op":"add_component","circuit":1,"kind":"Constant","position":[0,0]},
        {"op":"connect_ports","circuit":1,"from":{"id":2,"port":0},"to":{"id":1,"port":"clock"}}
    ]),false).unwrap();
    let before = b.snapshot();
    let mut op = json!({"op":"auto_partition","circuit":1,"appearance":{},"policy":{"subcircuits":{"auto_subcircuits":true}}});
    let empty = b.call("project_plan", json!({"op":op})).unwrap();
    assert!(empty.get("resolved_op").is_none());
    op["eligibility"] = json!({"include_kinds":["Plugin"]});
    let plan = b.call("project_plan", json!({"op":op})).unwrap();
    let replay = json!([plan["resolved_op"]]);
    assert_eq!(
        plan["proposal"]["extracted"][0]["impacts"][0]["plugin"]["plugin"],
        "org.slew.input"
    );
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, b"changed").unwrap();
    assert_eq!(b.patch(replay.clone(), false).unwrap_err().code, "conflict");
    fs::write(&path, bytes).unwrap();
    b.patch(replay, false).unwrap();
    let after = b.snapshot();
    assert_eq!(after["plugin_sources"], before["plugin_sources"]);
    assert_eq!(
        after["circuits"][1]["components"][0]["plugin"],
        before["circuits"][0]["components"][0]["plugin"]
    );
}

#[test]
fn w5_unspecified_width_direction_and_conflicting_slots() {
    let mut b = Board::new();
    let prefix = json!([
        {"op":"add_component","circuit":1,"kind":"Probe","position":[0,0]},
        {"op":"add_component","circuit":1,"kind":"Probe","position":[200,0]},
        {"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[200,0]}
    ]);
    let mut op = json!({"op":"extract_subcircuit","circuit":1,"name":"Cell","components":[{"id":1}],"appearance":{},"boundaries":[{"endpoint":{"id":2,"port":0}}]});
    let e = b.patch(joined(&prefix, &op), true).unwrap_err();
    assert_eq!(e.details["field_path"], "boundaries[0].bits");
    op["boundaries"][0]["bits"] = 4.into();
    let e = b.patch(joined(&prefix, &op), true).unwrap_err();
    assert_eq!(e.details["field_path"], "boundaries[0].output");
    op["boundaries"][0]["output"] = false.into();
    let plan = b
        .call("project_plan", json!({"prefix_ops":prefix,"op":op}))
        .unwrap();
    let actual = b
        .patch(joined(&prefix, &plan["resolved_op"]), true)
        .unwrap();
    assert_eq!(actual["changes"][3]["boundary_pins"][0]["bits"], 4);
    assert_eq!(plan["proposal"]["generated_pins"], json!([2]));
    assert_eq!(
        plan["proposal"]["inferred_fields"][0],
        json!(["label", "pin_at", "symbol_at"])
    );
    assert_eq!(plan["proposal"]["slots"], actual["changes"][3]["slots"]);
    op["appearance"] = json!({"width":100,"ports":[{"pin":{"label":"in_0"},"position":[0,20]}]});
    op["boundaries"][0]["symbol_at"] = json!([0, 20]);
    let e = b.patch(joined(&prefix, &op), true).unwrap_err();
    assert_eq!(e.details["field_path"], "boundaries[0].symbol_at");
    op["boundaries"][0]
        .as_object_mut()
        .unwrap()
        .remove("symbol_at");
    op["appearance"] = json!({"width":100,"height":60,"ports":[{"pin":{"label":"in_0"},"side":"north","offset":0}]});
    let plan = b
        .call("project_plan", json!({"prefix_ops":prefix,"op":op}))
        .unwrap();
    let receipt = b
        .patch(joined(&prefix, &plan["resolved_op"]), true)
        .unwrap();
    assert_eq!(
        plan["proposal"]["boundaries"][0]["symbol_at"],
        json!([0, 0])
    );
    assert_eq!(plan["proposal"]["recipe"], receipt["changes"][3]["recipe"]);
    assert_eq!(plan["proposal"]["symbol"], receipt["changes"][3]["symbol"]);
}

#[test]
fn w5_final_prefix_caps_checked_before_planning() {
    let mut b = Board::new();
    let before = b.snapshot();
    let prefix = json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,100]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[200,100],"properties":{"output":true,"facing":"west"}},
        {"op":"route_nets","circuit":1,"nets":[{"endpoints":[{"id":1,"port":0},{"id":2,"port":0}],"hard_limits":{"max_crossings":0}}]},
        {"op":"add_wire","circuit":1,"from":[100,0],"to":[100,200]},
        {"op":"add_component","circuit":1,"kind":"NOT Gate","position":[500,500]}
    ]);
    let op = json!({"op":"extract_subcircuit","circuit":1,"components":[{"id":5}],"name":"X","appearance":{}});
    let e = b
        .call("project_plan", json!({"prefix_ops":prefix,"op":op}))
        .unwrap_err();
    assert_eq!(e.details["constraint_op_index"], 2);
    assert_eq!(e.details["actual"], 1);
    assert_eq!(b.snapshot(), before);
}

#[test]
fn w5_routed_tunnels_recheck_the_child_limit() {
    let mut b = Board::new();
    let mut prefix = json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]},
        {"op":"add_component","circuit":1,"kind":"NOT Gate","position":[200,0]},
        {"op":"connect_ports","circuit":1,"from":{"id":1,"port":0},"to":{"id":2,"port":"in0"}}
    ]);
    let mut components = vec![json!({"id":2})];
    for i in 0..14 {
        prefix.as_array_mut().unwrap().push(
            json!({"op":"add_component","circuit":1,"kind":"Constant","position":[400,i*80]}),
        );
        components.push(json!({"id":4+i}));
    }
    let op = json!({"op":"auto_partition","circuit":1,"groups":[{"name":"Packed","appearance":{},"components":components}],
        "policy":{"routing":{"tunnel_policy":"global_only","max_fanout_direct":2},"subcircuits":{"max_components_per_sheet":16}}});
    let before = b.snapshot();
    let plan = b
        .call("project_plan", json!({"prefix_ops":prefix,"op":op}))
        .unwrap();
    assert_eq!(plan["proposal"]["extracted"][0]["budget"]["components"], 16);
    let e = b
        .patch(joined(&prefix, &plan["resolved_op"]), false)
        .unwrap_err();
    assert_eq!(e.details["stage"], "routed", "{e:?}");
    assert_eq!(e.details["actual"]["components"], 18);
    assert_eq!(e.details["group_index"], 0);
    assert_eq!(e.details["side"], "inside");
    assert_eq!(
        e.details["routing"]["inside"]["nets"][0]["tunnels_added"],
        2
    );
    assert_eq!(b.snapshot(), before);
    assert_eq!(
        plan,
        b.call("project_plan", json!({"prefix_ops":prefix,"op":op}))
            .unwrap()
    );
}
