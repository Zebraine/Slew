use super::{Request, Service, Temp, digest, json};
use serde_json::Value;
use std::{fs, path::Path};

fn call(service: &mut Service, tool: &str, arguments: Value) -> crate::Result<Value> {
    service.call(Request::from_json(
        json!({"tool":tool,"arguments":arguments}),
    )?)
}

#[test]
fn create_validates_destination_and_names_before_admission() {
    let dir = Temp::new();
    let mut service = Service::with_root(&dir.0).unwrap();
    for (args, code) in [
        (json!({"path":"wrong.circ"}), "invalid_arguments"),
        (json!({"path":"../bad.lrs"}), "path_outside_root"),
        (json!({"path":"missing/bad.lrs"}), "not_found"),
        (json!({"path":"a.lrs","main":" "}), "invalid_arguments"),
        (json!({"path":"a.lrs","id_seed":""}), "invalid_arguments"),
        (
            json!({"path":"a.lrs","id_seed":"z".repeat(129)}),
            "invalid_arguments",
        ),
        (json!({"path":"a.lrs","id_seed":null}), "invalid_arguments"),
    ] {
        assert_eq!(
            call(&mut service, "project_create", args).unwrap_err().code,
            code
        );
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.0.parent().unwrap(), dir.0.join("link")).unwrap();
        assert_eq!(
            call(&mut service, "project_create", json!({"path":"link/a.lrs"}))
                .unwrap_err()
                .code,
            "path_outside_root"
        );
    }
    assert!(service.sessions.is_empty());
    let summary = call(&mut service, "project_create", json!({"path":"a.lrs"})).unwrap();
    assert!(summary.get("id_seed").is_none());
    let snapshot = call(
        &mut service,
        "project_snapshot",
        json!({"session":summary["session_id"]}),
    )
    .unwrap();
    assert_eq!(snapshot["circuits"][0]["name"], "main");
    assert_eq!(snapshot["saved"], false);
    assert!(!dir.0.join("a.lrs").exists());
}

#[test]
fn first_save_requires_absence_or_a_matching_hash_then_tracks_the_source() {
    let dir = Temp::new();
    let mut service = Service::with_root(&dir.0).unwrap();
    let path = dir.0.join("top.lrs");
    let previous = b"original";
    let hash = digest::sha256(previous);
    fs::write(&path, previous).unwrap();
    let created = call(&mut service, "project_create", json!({"path":"top.lrs"})).unwrap();
    let id = &created["session_id"];
    for args in [
        json!({"session":id}),
        json!({"session":id,"expected_sha256":"0".repeat(64)}),
    ] {
        assert_eq!(
            call(&mut service, "project_save", args).unwrap_err().code,
            "conflict"
        );
        assert_eq!(fs::read(&path).unwrap(), previous);
        assert!(!dir.0.join("top.lrs.bak").exists());
    }
    let saved = call(
        &mut service,
        "project_save",
        json!({"session":id,"expected_sha256":hash.to_uppercase()}),
    )
    .unwrap();
    assert_eq!(
        fs::read(saved["backup_path"].as_str().unwrap()).unwrap(),
        previous
    );
    let bytes = fs::read(&path).unwrap();
    assert_eq!(saved["source_sha256"], digest::sha256(&bytes));
    let snap = call(&mut service, "project_snapshot", json!({"session":id})).unwrap();
    assert_eq!(snap["saved"], true);
    assert_eq!(snap["source_sha256"], saved["source_sha256"]);
    call(&mut service, "project_save", json!({"session":id})).unwrap();
    fs::write(&path, previous).unwrap();
    assert_eq!(
        call(
            &mut service,
            "project_save",
            json!({"session":id,"expected_sha256":hash})
        )
        .unwrap_err()
        .code,
        "conflict"
    );
    assert_eq!(
        call(&mut service, "project_save", json!({"session":id}))
            .unwrap_err()
            .code,
        "conflict"
    );
}

#[test]
fn seeded_creation_is_reproducible_across_services_and_previews() {
    let dir = Temp::new();
    let generate = |path: &str, seed: &str| {
        let mut service = Service::with_root(&dir.0).unwrap();
        let summary = call(
            &mut service,
            "project_create",
            json!({"path":path,"main":"Board","id_seed":seed}),
        )
        .unwrap();
        assert_eq!(summary["id_seed"], seed);
        assert_eq!(summary["saved"], false);
        assert_eq!(summary.get("source_sha256"), Some(&Value::Null));
        let id = &summary["session_id"];
        let before = call(&mut service, "project_snapshot", json!({"session":id})).unwrap();
        let patch = |dry_run| {
            json!({"session":id,"dry_run":dry_run,"ops":[
                {"op":"add_circuit","name":"Child","alias":"unit"},
                {"op":"add_component","kind":"Pin","position":[40,0],"circuit_alias":"unit","alias":"a.0-pin"},
                {"op":"add_component","kind":"subcircuit","circuit":1,"circuit_target_alias":"unit","position":[100,0]},
                {"op":"update_component","alias":"a.0-pin","properties":{"label":"Data"}},
                {"op":"set_main_circuit","alias":"unit"},
                {"op":"add_wire","circuit_alias":"unit","from":[0,0],"to":[80,0]}
            ]})
        };
        let dry = call(&mut service, "project_patch", patch(true)).unwrap();
        assert_eq!(
            call(&mut service, "project_snapshot", json!({"session":id})).unwrap(),
            before
        );
        let changes = call(&mut service, "project_patch", patch(false)).unwrap();
        assert_eq!(dry["changes"], changes["changes"]);
        let edits = &changes["changes"];
        assert_eq!(edits[0]["alias"], "unit");
        assert_eq!(edits[1]["alias"], "a.0-pin");
        assert_eq!(edits[1]["id"], edits[3]["id"]);
        assert_eq!(edits[2]["circuit_id"], edits[0]["id"]);
        assert_eq!(edits[5]["wire_ids"].as_array().unwrap().len(), 2);
        let snap = call(&mut service, "project_snapshot", json!({"session":id})).unwrap();
        assert_eq!(snap["main"], edits[0]["id"]);
        assert_eq!(
            snap["circuits"][0]["components"][0]["ports"][0]["name"],
            "Data"
        );
        assert!(!snap.to_string().contains("a.0-pin"));
        let error = call(
            &mut service,
            "project_patch",
            json!({"session":id,"dry_run":false,"ops":[{"op":"set_main_circuit","alias":"unit"}]}),
        )
        .unwrap_err();
        assert_eq!(error.code, "invalid_edit");
        let saved = call(&mut service, "project_save", json!({"session":id})).unwrap();
        assert_eq!(saved.get("backup_path"), Some(&Value::Null));
        let bytes = fs::read(dir.0.join(path)).unwrap();
        assert_eq!(saved["source_sha256"], digest::sha256(&bytes));
        (
            before["circuits"][0]["agent_id"].clone(),
            changes["changes"].clone(),
            bytes,
        )
    };
    let a = generate("a.lrs", "repeat");
    assert_eq!(a, generate("b.lrs", "repeat"));
    let b = generate("c.lrs", "different");
    assert_ne!(a.0, b.0);
    assert_ne!(a.1, b.1);
}

#[test]
fn convert_unsaved_rebases_relative_plugin_without_publishing_source() {
    let dir = Temp::new();
    let mut service = Service::with_root(&dir.0).unwrap();
    let path = dir.0.join("draft.lrs");
    fs::create_dir(dir.0.join("copies")).unwrap();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/input/input.wasm"),
        dir.0.join("input.wasm"),
    )
    .unwrap();
    let created = call(&mut service, "project_create", json!({"path":path})).unwrap();
    let session = &created["session_id"];
    let source =
        json!({"plugin":"org.slew.input","version":"1.0.0","path":"input.wasm","fallback":""});
    call(
        &mut service,
        "project_patch",
        json!({"session":session,"dry_run":false,"ops":[
            {"op":"add_circuit","name":"Child","alias":"child"},
            {"op":"add_plugin","circuit_alias":"child","alias":"keyboard","position":[0,0],"source":source,"tool":"keyboard"},
            {"op":"update_plugin","circuit_alias":"child","alias":"keyboard","properties":{"capacity":"5"}}
        ]}),
    )
    .unwrap();
    let output = "copies/export.lrs";
    call(
        &mut service,
        "project_convert",
        json!({"session":session,"output":output}),
    )
    .unwrap();
    assert!(!path.exists());
    let original = call(&mut service, "project_snapshot", json!({"session":session})).unwrap();
    assert_eq!(original["saved"], false);
    assert_eq!(original["plugin_sources"], json!([source]));
    let copy = call(&mut service, "project_open", json!({"path":output})).unwrap();
    assert!(copy.get("id_seed").is_none() && copy.get("saved").is_none());
    let snap = call(
        &mut service,
        "project_snapshot",
        json!({"session":copy["session_id"]}),
    )
    .unwrap();
    assert_eq!(snap["plugin_sources"][0]["fallback"], "");
    assert_eq!(
        Path::new(snap["plugin_sources"][0]["path"].as_str().unwrap()),
        Path::new("../input.wasm")
    );
    assert_eq!(
        snap["circuits"][1]["components"][0]["plugin"]["properties"]["capacity"],
        "5"
    );
    assert!(
        snap["circuits"][1]["components"][0]
            .get("plugin_error")
            .is_none()
    );
}

#[test]
fn invalid_aliases_and_mixed_references_roll_back_at_the_failing_operation() {
    let dir = Temp::new();
    let mut service = Service::with_root(&dir.0).unwrap();
    let created = call(&mut service, "project_create", json!({"path":"test.lrs"})).unwrap();
    let session = &created["session_id"];
    let before = call(&mut service, "project_snapshot", json!({"session":session})).unwrap();
    let child = json!({"op":"add_circuit","name":"Child","alias":"child"});
    let pin = json!({"op":"add_component","kind":"Pin","position":[0,0],"circuit_alias":"child","alias":"pin"});
    for (bad, code) in [
        (
            json!({"op":"add_component","circuit":1,"alias":"child","kind":"Pin","position":[0,0]}),
            "invalid_edit",
        ),
        (
            json!({"op":"set_main_circuit","alias":"later"}),
            "invalid_edit",
        ),
        (
            json!({"op":"set_main_circuit","alias":"pin"}),
            "invalid_edit",
        ),
        (
            json!({"op":"remove_component","alias":"pin","circuit":1}),
            "invalid_edit",
        ),
        (json!({"op":"remove_wire","alias":"pin"}), "invalid_edit"),
        (
            json!({"op":"move_component","alias":"child","position":[20,20]}),
            "invalid_edit",
        ),
        (
            json!({"op":"add_wire","circuit_alias":"pin","from":[0,0],"to":[20,0]}),
            "invalid_edit",
        ),
        (
            json!({"op":"add_component","circuit":1,"kind":"subcircuit","circuit_target_alias":"pin","position":[0,0]}),
            "invalid_edit",
        ),
        (
            json!({"op":"add_component","circuit":1,"kind":"subcircuit","circuit_id":2,"circuit_target_alias":"child","position":[0,0]}),
            "invalid_arguments",
        ),
        (
            json!({"op":"remove_component","id":1,"alias":"pin"}),
            "invalid_arguments",
        ),
        (
            json!({"op":"remove_component","circuit":2,"circuit_alias":"child","alias":"pin"}),
            "invalid_arguments",
        ),
        (
            json!({"op":"add_wire","circuit":2,"circuit_alias":"child","from":[0,0],"to":[20,0]}),
            "invalid_arguments",
        ),
        (
            json!({"op":"add_wire","alias":"wire","circuit":1,"from":[0,0],"to":[20,0]}),
            "invalid_arguments",
        ),
        (
            json!({"op":"add_circuit","name":"More","alias":"x".repeat(65)}),
            "invalid_edit",
        ),
        (
            json!({"op":"add_circuit","name":"More","alias":"a/b"}),
            "invalid_edit",
        ),
        (
            json!({"op":"add_circuit","name":"More","alias":""}),
            "invalid_edit",
        ),
    ] {
        let error = call(
            &mut service,
            "project_patch",
            json!({"session":session,"dry_run":false,
            "ops":[child,pin,bad,{"op":"add_circuit","name":"Later","alias":"later"}]}),
        )
        .unwrap_err();
        assert_eq!(error.code, code, "{bad}: {error:?}");
        assert_eq!(error.details["op_index"], 2, "{bad}");
        assert_eq!(
            call(&mut service, "project_snapshot", json!({"session":session})).unwrap(),
            before
        );
    }
}
