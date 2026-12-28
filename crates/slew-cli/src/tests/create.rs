use super::{Request, Service, Temp, digest, json};
use serde_json::Value;
use std::{fs, path::Path};

fn call(service: &mut Service, tool: &str, arguments: Value) -> crate::Result<Value> {
    service.call(Request::from_arguments(tool, arguments)?)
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
    assert_eq!(snapshot["has_baseline"], false);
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
        json!({"session":id,"guard":{"destination_sha256":"0".repeat(64)}}),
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
        json!({"session":id,"guard":{"destination_sha256":hash.to_uppercase()}}),
    )
    .unwrap();
    assert_eq!(
        fs::read(saved["backup_path"].as_str().unwrap()).unwrap(),
        previous
    );
    let bytes = fs::read(&path).unwrap();
    assert_eq!(saved["source_sha256"], digest::sha256(&bytes));
    let snap = call(&mut service, "project_snapshot", json!({"session":id})).unwrap();
    assert_eq!(snap["has_baseline"], true);
    assert_eq!(snap["source_sha256"], saved["source_sha256"]);
    call(&mut service, "project_save", json!({"session":id})).unwrap();
    fs::write(&path, previous).unwrap();
    assert_eq!(
        call(
            &mut service,
            "project_save",
            json!({"session":id,"guard":{"source_sha256":hash}})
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
        assert_eq!(summary["has_baseline"], false);
        assert_eq!(summary.get("source_sha256"), None);
        let id = &summary["session_id"];
        let before = call(&mut service, "project_snapshot", json!({"session":id})).unwrap();
        let patch = |dry_run| {
            json!({"session":id,"dry_run":dry_run,"ops":[
                {"op":"add_circuit","name":"Child","alias":"unit"},
                {"op":"add_component","kind":"Pin","position":[40,0],"circuit_alias":"unit","alias":"a.0-pin"},
                {"op":"add_component","kind":"subcircuit","circuit":1,"circuit_target_alias":"unit","position":[100,0]},
                {"op":"update_component","alias":"a.0-pin","properties":{"label":"Data"}},
                {"op":"set_main_circuit","alias":"unit"},
                {"op":"add_raw_wire","circuit_alias":"unit","from":[0,0],"to":[80,0]}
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
    assert_eq!(original["has_baseline"], false);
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

#[test]
fn protocol2_guards_check_live_state_cached_baseline_and_publication_independently() {
    let dir = Temp::new();
    let mut service = Service::with_root(&dir.0).unwrap();
    let created = call(
        &mut service,
        "project_create",
        json!({"path":"new.lrs","id_seed":"preconditions"}),
    )
    .unwrap();
    let id = &created["session_id"];
    assert_eq!(created["revision"], 0);
    assert_eq!(created["dirty"], true);
    assert_eq!(created["has_baseline"], false);
    assert!(created.get("source_sha256").is_none());
    let path = dir.0.join("new.lrs");
    let dest = dir.0.join("copy.lrs");
    let source = digest::sha256(b"late arrival");
    fs::write(&path, b"late arrival").unwrap();
    let mut invoke = |tool: &str, mut args: Value| {
        args["session"] = id.clone();
        call(&mut service, tool, args)
    };
    let absent = invoke("project_save", json!({"guard":{"revision":0}})).unwrap_err();
    assert_eq!(
        absent.details,
        json!({"field":"destination_sha256","expected":null,"actual":source})
    );
    let missing = invoke(
        "project_save",
        json!({"guard":{"revision":0,"source_sha256":source,"destination_sha256":source}}),
    )
    .unwrap_err();
    assert_eq!(
        missing.details,
        json!({"field":"source_sha256","expected":source,"actual":null})
    );
    let first = invoke(
        "project_save",
        json!({"guard":{"revision":0,"destination_sha256":source}}),
    )
    .unwrap();
    let hash = &first["source_sha256"];
    assert_eq!(first["revision"], 1);
    assert_eq!(first["dirty"], false);
    assert_eq!(first["has_baseline"], true);
    assert_eq!(
        fs::read(dir.0.join("new.lrs.bak")).unwrap(),
        b"late arrival"
    );
    let guard = json!({"revision":1,"source_sha256":hash});
    let plan = json!({"op":"reset_appearance","circuit":1});
    let ops = json!([{"op":"add_circuit","alias":"temp","name":"Temp"},{"op":"remove_circuit","alias":"temp"}]);
    for (tool, mut args) in [
        ("project_plan", json!({"op":plan})),
        ("project_patch", json!({"ops":ops})),
        ("project_save", json!({})),
        ("project_convert", json!({"output":"copy.lrs"})),
    ] {
        for (field, wrong) in [("revision", json!(0)), ("source_sha256", json!(source))] {
            args["guard"] = guard.clone();
            args["guard"][field] = wrong.clone();
            let error = invoke(tool, args.clone()).unwrap_err();
            assert_eq!(error.code, "conflict");
            assert_eq!(error.details["field"], field);
            assert_eq!(error.details["expected"], wrong);
            assert_eq!(error.details["actual"], guard[field]);
            if matches!(tool, "project_patch" | "project_plan") {
                assert_eq!(error.details["attribution"], "request");
                assert!(error.details.get("op_index").is_none());
            }
        }
        if tool != "project_convert" {
            args["guard"] = json!({"destination_sha256":hash});
            assert_eq!(invoke(tool, args).unwrap_err().code, "invalid_arguments");
        }
    }
    assert!(!dest.exists());
    assert_eq!(
        invoke("project_save", json!({"guard":guard})).unwrap()["revision"],
        1
    );
    let noop = invoke("project_patch", json!({"guard":guard,"ops":[]})).unwrap();
    assert_eq!(noop["revision"], 1);
    assert_eq!(noop["dirty"], false);
    let preview = invoke(
        "project_patch",
        json!({"guard":guard,"ops":ops,"dry_run":true}),
    )
    .unwrap();
    assert_eq!(preview["base_revision"], 1);
    assert_eq!(preview["revision"], 1);
    assert_eq!(preview["projected_revision"], 2);
    assert_eq!(preview["projected_dirty"], false);
    let allocated = invoke("project_patch", json!({"guard":guard,"ops":ops})).unwrap();
    assert_eq!(allocated["changes"], preview["changes"]);
    assert_eq!(allocated["changed"], false);
    assert_eq!(allocated["revision"], 2);
    assert_eq!(allocated["dirty"], false);
    assert_eq!(allocated["source_sha256"], *hash);
    let stale = invoke("project_plan", json!({"guard":guard,"op":plan})).unwrap_err();
    assert_eq!(stale.details["actual"], 2);
    fs::write(&dest, b"existing").unwrap();
    let old = digest::sha256(b"existing");
    let mut conversion = json!({"output":"copy.lrs","guard":{"revision":2,"source_sha256":hash,"destination_sha256":source}});
    assert_eq!(
        invoke("project_convert", conversion.clone())
            .unwrap_err()
            .details["actual"],
        old
    );
    assert_eq!(fs::read(&dest).unwrap(), b"existing");
    assert!(!dir.0.join("copy.lrs.bak").exists());
    conversion["guard"]["destination_sha256"] = old.into();
    let converted = invoke("project_convert", conversion).unwrap();
    assert_eq!(converted["revision"], 2);
    assert_eq!(converted["source_sha256"], *hash);
    assert_eq!(converted["has_baseline"], true);
    assert_eq!(fs::read(dir.0.join("copy.lrs.bak")).unwrap(), b"existing");
    assert_eq!(
        invoke("project_snapshot", json!({})).unwrap()["path"],
        created["path"]
    );

    fs::write(&path, b"late arrival").unwrap();
    let changed=invoke("project_patch",json!({"guard":{"revision":2,"source_sha256":hash},"ops":[{"op":"add_circuit","name":"Unsaved"}]})).unwrap();
    assert_eq!(changed["dirty"], true);
    assert_eq!(changed["revision"], 3);
    assert_eq!(changed["source_sha256"], *hash);
    for (tool, mut args) in [
        ("project_save", json!({})),
        ("project_convert", json!({"output":"new-copy.lrs"})),
    ] {
        args["guard"] = json!({"revision":3,"source_sha256":hash});
        let e = invoke(tool, args).unwrap_err();
        assert_eq!(e.code, "conflict");
        assert_eq!(
            e.details,
            json!({"field":"source_sha256","expected":hash,"actual":source})
        );
    }
    assert_eq!(fs::read(&path).unwrap(), b"late arrival");
    assert!(!dir.0.join("new-copy.lrs").exists());
    assert_eq!(
        invoke("project_snapshot", json!({})).unwrap()["revision"],
        3
    );
}

#[test]
fn protocol2_plan_and_preview_identify_forks_and_ignore_simulation_restores() {
    let dir = Temp::new();
    let mut service = Service::with_root(&dir.0).unwrap();
    let path = dir.0.join("guard.lrs");
    fs::write(
        &path,
        include_bytes!("../../../../examples/cli/counter.lrs"),
    )
    .unwrap();
    let opened = call(&mut service, "project_open", json!({"path":path})).unwrap();
    let parent = &opened["session_id"];
    call(&mut service, "simulation_open", json!({"session":parent})).unwrap();
    let checkpoint = call(
        &mut service,
        "simulation_checkpoint",
        json!({"session":parent}),
    )
    .unwrap();
    let fork = call(&mut service, "simulation_fork", json!({"session":parent})).unwrap();
    assert_ne!(fork["session_id"], *parent);
    assert_eq!(fork["revision"], opened["revision"]);
    call(&mut service, "simulation_tick", json!({"session":parent})).unwrap();
    call(
        &mut service,
        "simulation_restore",
        json!({"session":parent,"checkpoint":checkpoint["checkpoint_id"]}),
    )
    .unwrap();
    for session in [parent, &fork["session_id"]] {
        let op = json!({"op":"reset_appearance","circuit":opened["main"]});
        let guard = json!({"revision":0,"source_sha256":opened["source_sha256"]});
        for (tool, args) in [
            (
                "project_plan",
                json!({"session":session,"guard":guard,"op":op}),
            ),
            (
                "project_patch",
                json!({"session":session,"guard":guard,"ops":[op],"dry_run":true}),
            ),
        ] {
            let review = call(&mut service, tool, args).unwrap();
            assert_eq!(review["session_id"], *session);
            assert_eq!(review["base_revision"], 0);
            assert_eq!(review["revision"], 0);
            assert_eq!(review["dirty"], false);
            assert_eq!(review["has_baseline"], true);
            assert_eq!(review["source_sha256"], opened["source_sha256"]);
        }
    }
}

#[test]
fn protocol2_directions_preserve_seeded_component_wire_and_native_bytes() {
    // Captured with the base CLI for identical lowercase and display-cased
    // property inputs. Only the private seed spelling differs in Protocol 2.
    for (case, component, hash) in [
        (
            "lowercase",
            "c-9ea231a7446fe83f7cecbad469b093e4",
            "d6d3beca25656b250e0340d7ee91023dbba501e7bff2595576d64b8314e6a1a4",
        ),
        (
            "display",
            "c-e5676be50fc28ffeceeecd8657ecae71",
            "1a94fc98d1a78af502ebe3ddab58c90af3189dd66de57d28856945d213e46167",
        ),
    ] {
        let dir = Temp::new();
        let mut service = Service::with_root(&dir.0).unwrap();
        let created = call(
            &mut service,
            "project_create",
            json!({"path":"seed.lrs","id_seed":"directions","seed_direction_case":case}),
        )
        .unwrap();
        let id = &created["session_id"];
        let changes=call(&mut service,"project_patch",json!({"session":id,"inspect":["diff"],"ops":[
            {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"properties":{"facing":"west","label_facing":"north","label":"West"}},
            {"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[80,0]}
        ]})).unwrap();
        assert_eq!(changes["changes"][0]["agent_id"], component);
        assert_eq!(
            changes["changes"][1]["agent_id"],
            "w-4f388dfc3d7d8039fa3088a438e58ff7"
        );
        assert_eq!(changes["changes"][0]["properties"]["label"], "West");
        assert_eq!(changes["changes"][0]["properties"]["label_facing"], "north");
        assert_eq!(
            changes["diff"]["circuits"][0]["components"][0]["after"]["facing"],
            "west"
        );
        assert_eq!(changes["final"][0]["components"][0]["facing"], "west");
        assert!(!changes.to_string().contains("facing_key"));
        let saved = call(&mut service, "project_save", json!({"session":id})).unwrap();
        assert_eq!(saved["source_sha256"], hash);
    }
}
