use super::{Board, Value, json};

fn apply_reviewed(b: &mut Board, op: Value) -> Value {
    let before = b.snapshot();
    let plan = b.call("project_plan", json!({"op":op})).unwrap();
    let preview = b.patch(json!([op]), true).unwrap();
    assert_eq!(plan["proposal"], preview["changes"][0]);
    assert_eq!(b.snapshot(), before);
    let result = b
        .call(
            "project_patch",
            json!({"ops":[op],"inspect":["diff"],"guard":{"revision":plan["base_revision"]}}),
        )
        .unwrap();
    for field in ["identity", "changes", "diff"] {
        assert_eq!(result[field], preview[field]);
    }
    result
}

#[test]
fn w4_centered_default_requires_opt_in_and_an_exact_replacement() {
    let mut b = Board::new();
    b.patch(json!([{"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"properties":{"label":"A"}}]),false).unwrap();
    let before = b.snapshot();
    let symbol = &before["circuits"][0]["appearance"];
    assert_eq!(symbol["kind"], "default");
    assert_eq!(symbol["anchor"], json!([0, 15]));
    assert_eq!(symbol["editable_anchor"], json!([100, 100]));
    assert_eq!(symbol["ports"][0]["drawing"], json!([0, 15]));
    assert_eq!(symbol["ports"][0]["editable_drawing"], json!([100, 100]));
    assert_eq!(symbol["ports"][0]["requires_replacement"], true);

    let mut op = json!({"op":"update_appearance","circuit":1,"bindings":[]});
    let err = b.patch(json!([op]), false).unwrap_err();
    assert_eq!(err.details["field_path"], "materialize_default");
    op["materialize_default"] = true.into();
    let err = b.call("project_plan", json!({"op":op})).unwrap_err();
    assert_eq!(err.details["field_path"], "bindings");
    assert_eq!(err.details["missing_pins"], json!([1]));
    for at in [[0, 15], [100, 105], [1_000_010, 0]] {
        op["bindings"] = json!([{"pin":{"id":1},"position":at}]);
        let err = b.patch(json!([op]), false).unwrap_err();
        assert_eq!(err.details["field_path"], "bindings[0].position");
        assert_eq!(err.details["pin"], 1);
    }
    assert_eq!(before, b.snapshot());
    op["bindings"] = json!([{"pin":{"label":"A"},"position":[100,110]}]);
    let result = apply_reviewed(&mut b, op);
    let update = &result["changes"][0];
    assert_eq!(update["materialized_default"], true);
    assert_eq!(update["default_appearance"], *symbol);
    assert_eq!(update["slots"][0]["drawing"], json!([100, 110]));
    assert_eq!(update["slots"][0]["offset"], json!([0, 10]));
    assert!(update.get("recipe").is_none());
    let snap = b
        .call("project_snapshot", json!({"fields":["artwork"]}))
        .unwrap();
    let custom = &snap["circuits"][0]["appearance"];
    assert_eq!(custom["kind"], "custom");
    assert_eq!(custom["anchor"], symbol["editable_anchor"]);
    assert_eq!(custom["shape_count"], 2);
    assert_eq!(
        custom["artwork"][0]["geometry"]["rect"]["a"],
        json!({"x":100,"y":85})
    );
    assert!(custom["artwork"][1]["geometry"].get("curve").is_some());
    let reset = apply_reviewed(&mut b, json!({"op":"reset_appearance","circuit":1}));
    assert_eq!(reset["changes"][0]["slots"], symbol["ports"]);
    assert_eq!(b.snapshot()["circuits"][0]["appearance"], *symbol);
}

#[test]
fn w4_explicit_packages_guard_replacement_and_report_selectors_and_generated_slots() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"properties":{"label":"A"}},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,40],"properties":{"label":"A"}},
        {"op":"add_component","circuit":1,"kind":"LED","position":[90,40]},
        {"op":"add_circuit","name":"Other"},
        {"op":"add_component","circuit":2,"kind":"Pin","position":[0,0]}
    ]),false).unwrap();
    let before = b.snapshot();
    let foreign = &before["circuits"][1]["components"][0]["agent_id"];
    let mut op = json!({"op":"set_appearance","circuit":1,"title":"","ports":[]});
    for (ports, missing) in [
        (json!([]), json!([1, 2])),
        (
            json!([{"pin":{"id":2},"side":"west","offset":10}]),
            json!([1]),
        ),
    ] {
        op["ports"] = ports;
        let err = b.patch(json!([op]), false).unwrap_err();
        assert_eq!(err.details["missing_pins"], missing);
        assert_eq!(err.details["field_path"], "ports");
    }
    op["require_all_pins"] = false.into();
    let result = apply_reviewed(&mut b, op.clone());
    let change = &result["changes"][0];
    assert_eq!(change["generated_pins"], json!([1]));
    assert_eq!(change["slots"][0]["drawing"], json!([0, 30]));
    assert_eq!(change["recipe"]["ports"].as_array().unwrap().len(), 2);
    assert_eq!(change["recipe"]["title"], "");
    let before = b.snapshot();
    assert_eq!(before["circuits"][0]["appearance"]["shape_count"], 3);
    for replace in [None, Some(false)] {
        if let Some(flag) = replace {
            op["replace_artwork"] = flag.into();
        }
        let err = b.call("project_plan", json!({"op":op})).unwrap_err();
        assert_eq!(err.details["field_path"], "replace_artwork");
    }
    op["replace_artwork"] = true.into();
    for target in [
        json!({"agent_id":foreign}),
        json!({"id":3}),
        json!({"label":"A"}),
        json!({"alias":"missing"}),
    ] {
        op["ports"][0]["pin"] = target.clone();
        let err = b.patch(json!([op]), false).unwrap_err();
        assert_eq!(err.details["field_path"], "ports[0].pin");
        assert_eq!(err.details["selector"], target);
        if target.get("label").is_some() {
            assert_eq!(err.code, "ambiguous_target");
        }
        let update = json!({"op":"update_appearance","circuit":1,"bindings":[{"pin":target,"position":[0,40]}]});
        let err = b.patch(json!([update]), false).unwrap_err();
        assert_eq!(err.details["field_path"], "bindings[0].pin");
        assert_eq!(err.details["selector"], target);
    }
    op["ports"] = json!([{"pin":{"id":1},"position":[0,10]},{"pin":{"id":1},"side":"south"}]);
    let err = b.patch(json!([op]), false).unwrap_err();
    assert_eq!(err.details["field_path"], "ports[1].pin");
    assert_eq!(err.details["pin"], 1);
    for (op, path) in [
        (
            json!({"op":"update_appearance","circuit":1,"preserve_artwork":true,"bindings":[]}),
            "ops[0].preserve_artwork",
        ),
        (
            json!({"op":"set_appearance","circuit":1,"replace_artwork":1}),
            "ops[0].replace_artwork",
        ),
        (
            json!({"op":"set_appearance","circuit":1,"ports":[{"pin":{"id":1},"side":"North"}]}),
            "ops[0].ports[0].side",
        ),
        (
            json!({"op":"update_appearance","circuit":1,"bindings":[{"pin":{"id":1},"position":[0,4294967296u64]}]}),
            "ops[0].bindings[0].position",
        ),
    ] {
        let err = b.patch(json!([op]), false).unwrap_err();
        assert_eq!(err.code, "invalid_arguments");
        assert_eq!(err.details["field_path"], path);
        if path.contains("[0].side") || path.contains("[0].position") {
            assert_eq!(err.details["selector"], json!({"id":1}));
        }
    }
    let err = b
        .patch(
            json!([{"op":"reset_appearance","circuit_alias":"unknown"}]),
            false,
        )
        .unwrap_err();
    assert_eq!(err.details["field_path"], "circuit_alias");
    assert_eq!(err.details["selector"], json!({"circuit_alias":"unknown"}));
    assert_eq!(before, b.snapshot());
    op["ports"] = json!([]);
    apply_reviewed(&mut b, op);
}

fn check_effects(result: &Value, count: usize) {
    let change = &result["changes"][0];
    assert_eq!(change["binding_changes"].as_array().unwrap().len(), count);
    assert_eq!(change["parent_contacts"].as_array().unwrap().len(), 2);
    assert_eq!(result["diff"]["coverage"]["complete"], true);
    let ops = result["identity"]["operations"].as_array().unwrap();
    for (i, circuit) in [1, 3].into_iter().enumerate() {
        let contact = &change["parent_contacts"][i];
        assert_eq!(contact["circuit"], circuit);
        let sheet = &result["diff"]["circuits"][circuit - 1];
        assert_eq!(sheet["wires"], json!([]));
        for key in ["component", "before", "after"] {
            assert_eq!(contact[key], sheet["parent_contacts"][0][key]);
        }
        assert!(ops.iter().any(|entry| entry["field_path"] == format!("parent_contacts[{i}]") &&
            result["identity"]["objects"][entry["object"].as_u64().unwrap() as usize]["circuit"]==circuit));
    }
    let bindings: Vec<_> = result["diff"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["field"] == "binding")
        .collect();
    assert_eq!(bindings.len(), count);
    for (i, binding) in bindings.iter().enumerate() {
        for key in ["pin", "before", "after"] {
            assert_eq!(change["binding_changes"][i][key], binding[key]);
        }
        assert!(ops.iter().any(
            |entry| entry["field_path"] == format!("binding_changes[{i}]")
                && result["identity"]["objects"][entry["object"].as_u64().unwrap() as usize]["id"]
                    == binding["pin"]
        ));
    }
}

#[test]
fn w4_swaps_and_pin_reconciliation_report_every_parent_and_preserve_wires() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_circuit","name":"Child"},
        {"op":"add_circuit","name":"Other"},
        {"op":"add_component","circuit":2,"kind":"Pin","position":[0,0]},
        {"op":"add_component","circuit":2,"kind":"Pin","position":[0,60]},
        {"op":"set_appearance","circuit":2,"width":80,"height":80,"ports":[
            {"pin":{"id":1},"position":[0,10]},{"pin":{"id":2},"position":[0,30]}]},
        {"op":"add_component","circuit":1,"kind":"Subcircuit","circuit_id":2,"position":[200,100]},
        {"op":"add_component","circuit":3,"kind":"Subcircuit","circuit_id":2,"position":[200,100],"properties":{"facing":"south"}},
        {"op":"add_raw_wire","circuit":1,"from":[50,110],"to":[200,110]},
        {"op":"add_raw_wire","circuit":1,"from":[50,140],"to":[300,140]},
        {"op":"add_raw_wire","circuit":3,"from":[190,0],"to":[190,100]}
    ]),false).unwrap();
    let before = b.snapshot();
    let mut op = json!({"op":"update_appearance","circuit":2,"bindings":[{"pin":{"id":1},"position":[0,30]}]});
    let err = b.patch(json!([op]), false).unwrap_err();
    assert_eq!(err.details["conflicting_pin"], 2);
    op["bindings"]
        .as_array_mut()
        .unwrap()
        .push(json!({"pin":{"id":1},"position":[0,10]}));
    let err = b.patch(json!([op]), false).unwrap_err();
    assert_eq!(err.details["field_path"], "bindings[1].pin");
    assert_eq!(b.snapshot(), before);
    op["bindings"][1]["pin"]["id"] = 2.into();
    let swapped = apply_reviewed(&mut b, op);
    check_effects(&swapped, 2);
    assert_eq!(swapped["changes"][0]["materialized_default"], false);
    let slots = &swapped["changes"][0]["slots"];
    assert_eq!(slots[0]["drawing"], json!([0, 30]));
    assert_eq!(slots[1]["drawing"], json!([0, 10]));
    let patch = |b: &mut Board, op: Value| {
        b.call("project_patch", json!({"ops":[op],"inspect":["diff"]}))
            .unwrap()
    };
    let added = patch(
        &mut b,
        json!({"op":"add_component","circuit":2,"kind":"Pin","position":[0,20]}),
    );
    check_effects(&added, 1);
    let binding = &added["changes"][0]["binding_changes"][0];
    assert!(binding["before"].is_null());
    assert_eq!(binding["after"], json!([0, 40]));
    let edited = b.snapshot();
    let ports = &edited["circuits"][1]["appearance"]["ports"];
    for i in [0, 1] {
        assert_eq!(ports[i], slots[i]);
    }
    let removed = patch(
        &mut b,
        json!({"op":"remove_component","circuit":2,"id":binding["pin"]}),
    );
    check_effects(&removed, 1);
    assert!(removed["changes"][0]["binding_changes"][0]["after"].is_null());
    assert_eq!(b.snapshot()["circuits"][1]["appearance"]["ports"], *slots);
    let reset = apply_reviewed(&mut b, json!({"op":"reset_appearance","circuit":2}));
    check_effects(&reset, 2);
    let after = b.snapshot();
    for i in [0, 2] {
        assert_eq!(
            before["circuits"][i]["wires"],
            after["circuits"][i]["wires"]
        );
    }
}
