use super::{Session, action_project::register_file};
use serde_json::{Value, json};

#[test]
fn text_keyboard_actions_use_the_loaded_binding_in_sessions_tests_and_batches() {
    use super::{Temp, memory_project::native, open};
    use slew_core::{
        Component, Point, Project,
        plugin::{PluginSource, api},
    };
    use std::{fs, path::Path};

    let manifest = api::Manifest {
        abi: api::ABI_VERSION,
        id: "test.text".into(),
        version: "1".into(),
        name: "Text".into(),
        tools: vec![api::Tool {
            id: "console".into(),
            name: "Console".into(),
            bounds: [[0, 0], [10, 10]],
            ports: vec![],
            graphics: vec![],
            properties: vec![],
            actions: vec![api::Action {
                id: "input".into(),
                label: "Input".into(),
                argument: Some("Event".into()),
            }],
        }],
    };
    let mut project = Project::default();
    let id = project
        .main_circuit_mut()
        .circuit
        .add_component(Component::from_plugin(
            manifest.components().remove(0),
            Point::ZERO,
        ));
    project.plugin_sources.push(PluginSource {
        plugin: manifest.id.clone(),
        version: manifest.version.clone(),
        path: "text.wasm".into(),
        fallback: String::new(),
    });
    // This guest accepts every evaluation. The host must reject
    // malformed events before they reach it.
    let describe = serde_json::to_string(&api::Response::Manifest(manifest)).unwrap();
    let binding = r#"{"keyboards":[{"tool":"console","action":"input","keys":[],"text":true}]}"#;
    let update = r#"{"type":"update","data":{"outputs":[],"state":[],"graphics":[]}}"#;
    let contract = r#"{"type":"stable_contract","data":{"outputs":[],"graphics_inputs":[],"state_inputs":null}}"#;
    let outputs = r#"{"type":"stable_outputs","data":{"outputs":[],"graphics":[]}}"#;
    let packed = |s: &str, offset: u64| (s.len() as u64) << 32 | offset;
    let wasm = wat::parse_str(format!(
        r#"(module
        (memory (export "memory") 1)
        (data (i32.const 4096) {describe:?})
        (data (i32.const 8192) {binding:?})
        (data (i32.const 12288) {update:?})
        (data (i32.const 16384) {contract:?})
        (data (i32.const 20480) {outputs:?})
        (func (export "slew_abi5") (result i32) i32.const 5)
        (func (export "slew_interaction_version") (result i32) i32.const 1)
        (func (export "slew_interaction") (result i64) i64.const {})
        (func (export "slew_buffer") (param i32) (result i32) i32.const 0)
        (func (export "slew_call") (param i32) (result i64)
            i32.const 9 i32.load8_u i32.const 100 i32.eq if i64.const {} return end
            i32.const 9 i32.load8_u i32.const 101 i32.eq if i64.const {} return end
            i32.const 16 i32.load8_u i32.const 99 i32.eq if i64.const {} return end
            i64.const {}))"#,
        packed(binding, 8192),
        packed(&describe, 4096),
        packed(update, 12288),
        packed(contract, 16384),
        packed(outputs, 20480)
    ))
    .unwrap();
    let temp = Temp::new();
    fs::write(temp.0.join("text.wasm"), wasm).unwrap();
    fs::write(temp.0.join("test.lrs"), native(project)).unwrap();
    let mut service = crate::Service::with_root(&temp.0).unwrap();
    let mut s = Session {
        id: open(&mut service, Path::new("test.lrs")),
        service,
        temp,
    };
    let snapshot = s.call("project_snapshot", json!({})).unwrap();
    assert_eq!(
        snapshot["circuits"][0]["components"][0]["tool"]["keyboard"],
        json!({"action":"input","keys":[],"text":true})
    );
    s.call("simulation_open", json!({})).unwrap();
    let args =
        |event: serde_json::Value| json!({"id":id,"action":"input","argument":event.to_string()});
    let mut steps = vec![];
    for event in [
        json!({"type":"text","text":"Hello 界"}),
        json!({"type":"special","key":"Tab"}),
        json!({"type":"ctrl","key":"Q"}),
        json!({"type":"release_all"}),
    ] {
        s.act("simulation_plugin_action", args(event.clone()));
        steps.push(
            json!({"plugin_action":{"target":id,"action":"input","argument":event.to_string()}}),
        );
    }
    for event in [
        json!({"type":"text","text":"x".repeat(257)}),
        json!({"type":"ctrl","key":"Enter"}),
        json!({"type":"key","key":"Q","pressed":true}),
    ] {
        assert_eq!(
            s.call("simulation_plugin_action", args(event))
                .unwrap_err()
                .code,
            "invalid_argument"
        );
    }
    let case = json!({"steps":steps});
    assert_eq!(
        s.call("simulation_test", case.clone()).unwrap()["passed"],
        true
    );
    let batch = s.call("simulation_batch", json!({"cases":[case]})).unwrap();
    assert_eq!(batch["passed"], true, "{batch}");
}

#[test]
fn register_file_actions_change_private_state_and_drive_the_selected_register() {
    let mut s = Session::new(&register_file());
    let snapshot = s.call("project_snapshot", json!({})).unwrap();
    let rf = &snapshot["circuits"][0]["components"][0];
    let write = json!({"id":rf["id"],"action":"write","argument":"1 DEADBEEF"});
    assert_eq!(
        s.call("simulation_plugin_action", write.clone())
            .unwrap_err()
            .code,
        "simulation_not_open"
    );
    let initial = s.call("simulation_open", json!({})).unwrap();

    assert_eq!(initial["probes"][0]["value"]["number"], 0);
    let first = s.act("simulation_plugin_action", write.clone());
    assert_eq!(first["action"], "plugin_action");
    assert_eq!(first["changed"], true);
    assert_eq!(
        first["state"]["probes"][0]["value"]["number"],
        0xdead_beefu32
    );
    assert_eq!(first["state"]["ticks"], 0);
    assert_eq!(first["state"]["pending_count"], 0);
    assert_eq!(s.act("simulation_plugin_action", write)["changed"], false);
    let hidden = json!({"agent_id":rf["agent_id"],"action":"write","argument":"2 FACE"});
    let second = s.act("simulation_plugin_action", hidden.clone());
    assert_eq!(second["changed"], true);
    assert_eq!(second["state"]["probes"], first["state"]["probes"]);
    assert_eq!(s.act("simulation_plugin_action", hidden)["changed"], false);
    assert_eq!(s.call("project_snapshot", json!({})).unwrap(), snapshot);
}

#[test]
fn w8_paused_actions_keep_outputs_pending_and_guest_errors_can_be_reset() {
    let mut s = Session::new(&register_file());
    // First materialize the legacy objects' agent IDs so explicit saves can be compared byte for byte.
    let saved = s.call("project_save", json!({})).unwrap();
    let path = s.temp.0.join("test.circ");
    let bytes = std::fs::read(&path).unwrap();
    let snapshot = s.call("project_snapshot", json!({})).unwrap();
    let rf = &snapshot["circuits"][0]["components"][0];
    let write = |word: &str| json!({"agent_id":rf["agent_id"],"action":"write","argument":word});
    s.call("simulation_open", json!({})).unwrap();
    let pause = s.act("simulation_set_enabled", json!({"enabled":false}));
    let mut command = write("1 DEADBEEF");
    command["report"] = true.into();
    let queued = s.act("simulation_plugin_action", command);
    assert_eq!(queued.get("fault"), Some(&Value::Null));
    assert_eq!(queued["report"]["pending"], true);
    assert_eq!(queued["changed"], true);
    let state = &queued["state"];
    assert_eq!(state["enabled"], false);
    assert_eq!(state["steps"], pause["state"]["steps"]);
    assert_eq!(state["ticks"], pause["state"]["ticks"]);
    assert_eq!(state["probes"][0]["value"]["number"], 0);
    assert!(state["pending_count"].as_u64().unwrap() > 0);
    // Rejected arguments must not accidentally settle the outstanding write.
    let invalid = write(&"é".repeat(513));
    assert_eq!(
        s.call("simulation_plugin_action", invalid)
            .unwrap_err()
            .code,
        "invalid_argument"
    );
    assert_eq!(s.state(), *state);
    let settled = s.act("simulation_settle", json!({}));
    assert_eq!(settled["state"]["enabled"], false);
    assert_eq!(
        settled["state"]["probes"][0]["value"]["number"],
        0xdead_beefu32
    );
    assert_eq!(settled["state"]["pending_count"], 0);
    assert_eq!(settled["state"]["ticks"], 0);

    // Register 0 is read-only in this Wasm. Its diagnostic must survive a paused action.
    let error = s
        .call("simulation_plugin_action", write("0 FF"))
        .unwrap_err();
    assert_eq!(error.code, "plugin_error");
    assert!(error.message.contains("1–31"), "{}", error.message);
    let failed = s.state();
    assert!(error.details.get("state").is_none());
    assert_eq!(
        error.details["recovery_hints"],
        json!(["restore_checkpoint", "reset_then_settle_or_enable"])
    );
    for k in ["enabled", "pending_count", "settled"] {
        assert_eq!(error.details[k], failed[k]);
    }
    assert!(error.details.to_string().len() < 2048);
    assert_eq!(failed["fault"]["reason"], "plugin");
    assert_eq!(failed["fault"]["component"], rf["id"]);
    assert_eq!(failed["fault"], error.details["fault"]);
    assert_eq!(failed["report"], error.details["report"]);
    assert!(failed.get("error").is_none() && failed.get("failure").is_none());
    let prior = s
        .call(
            "simulation_run",
            json!({"ticks":0,"until":{"target":{"id":1,"port":0},"op":"is_known"}}),
        )
        .unwrap_err();
    assert_eq!(prior.code, "invalid_state");
    assert_eq!(prior.details["fault"], failed["fault"]);
    assert!(prior.details.get("deadline").is_none());
    assert_eq!(failed["enabled"], false);
    assert!(
        failed["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["problem"] == "plugin_error" && d["components"] == json!([rf["id"]]))
    );
    assert_eq!(
        s.call("simulation_plugin_action", write("1 01"))
            .unwrap_err()
            .code,
        "invalid_state"
    );
    assert_eq!(s.state(), failed);
    let reset = s.act("simulation_reset", json!({}));
    assert!(reset["state"].get("fault") == Some(&Value::Null));
    for k in ["enabled", "fault", "pending_count", "settled"] {
        assert_eq!(reset.get(k), reset["state"].get(k));
    }
    assert_eq!(reset["enabled"], false);
    assert_eq!(reset["state"]["probes"][0]["value"]["number"], 0);
    s.act("simulation_set_enabled", json!({"enabled":true}));
    let repaired = s.act("simulation_plugin_action", write("1 ABC"));
    assert_eq!(repaired["state"]["probes"][0]["value"]["number"], 0xabc);
    assert_eq!(repaired["state"]["ticks"], 0);

    assert_eq!(s.call("project_snapshot", json!({})).unwrap(), snapshot);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let again = s
        .call(
            "project_save",
            json!({"guard":{"source_sha256":saved["source_sha256"]}}),
        )
        .unwrap();
    assert_eq!(again["source_sha256"], saved["source_sha256"]);
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn validation_rejects_nested_targets_and_invalid_arguments_without_execution() {
    let mut project = register_file();
    let child = project.add("child".into()).unwrap();
    let rf = project.main_circuit().circuit.components[0].clone();
    project
        .circuit_mut(child)
        .unwrap()
        .circuit
        .add_component(rf);
    let mut s = Session::new(&project);
    let snap = s.call("project_snapshot", json!({})).unwrap();
    let main = &snap["circuits"][0]["components"];
    let nested = &snap["circuits"][1]["components"][0];
    s.call("simulation_open", json!({})).unwrap();
    let before = s.state();
    for (args, code) in [
        (
            json!({"id":main[1]["id"],"action":"write"}),
            "invalid_plugin_target",
        ),
        (json!({"id":999,"action":"write"}), "invalid_plugin_target"),
        (
            json!({"agent_id":nested["agent_id"],"action":"write"}),
            "invalid_plugin_target",
        ),
        (
            json!({"agent_id":"not-a-component","action":"write"}),
            "invalid_plugin_target",
        ),
        (
            json!({"id":main[0]["id"],"action":"missing"}),
            "invalid_action",
        ),
        (
            json!({"id":main[0]["id"],"action":"write","argument":"x".repeat(1025)}),
            "invalid_argument",
        ),
        (
            json!({"id":main[0]["id"],"action":"write","path":[1]}),
            "invalid_arguments",
        ),
    ] {
        assert_eq!(
            s.call("simulation_plugin_action", args).unwrap_err().code,
            code
        );
        assert_eq!(s.state(), before);
    }
    let full = format!("{:1024}", "1 A");
    assert_eq!(
        s.act(
            "simulation_plugin_action",
            json!({"id":main[0]["id"],"action":"write","argument":full})
        )["state"]["probes"][0]["value"]["number"],
        10
    );
}

#[test]
fn action_without_an_argument_rejects_text_and_a_missing_module_never_reports_success() {
    // An offline saved tool still describes its argument contract.
    let mut p = register_file();
    p.plugin_sources[0].path = "missing.wasm".into();
    p.main_circuit_mut().circuit.components[0]
        .plugin
        .as_mut()
        .unwrap()
        .tool
        .actions[0]
        .argument = None;
    let mut s = Session::new(&p);
    s.call("simulation_open", json!({})).unwrap();
    let before = s.state();
    assert_eq!(before["plugins"][0]["status"], "missing");
    for (args, code) in [
        (
            json!({"id":1,"action":"write","argument":"x"}),
            "invalid_argument",
        ),
        (
            json!({"id":1,"action":"write","argument":""}),
            "plugin_error",
        ),
        (json!({"id":1,"action":"write"}), "plugin_error"),
    ] {
        assert_eq!(
            s.call("simulation_plugin_action", args).unwrap_err().code,
            code
        );
        assert_eq!(s.state(), before);
    }
}

#[test]
fn stable_compiles_level_triggered_register_files() {
    for trigger in ["high", "low"] {
        let mut project = register_file();
        project.main_circuit_mut().circuit.components[0]
            .plugin
            .as_mut()
            .unwrap()
            .properties
            .insert("trigger".into(), trigger.into());
        let mut session = Session::new(&project);
        let state = session.call("simulation_open", json!({})).unwrap();
        assert!(state.get("fault") == Some(&Value::Null));
    }
}

#[test]
fn explain_missing_plugin_reports_the_committed_fault_and_stops() {
    use super::{Temp, memory_project::native, open};
    let mut p = register_file();
    p.plugin_sources[0].path = "missing.wasm".into();
    let temp = Temp::new();
    let path = temp.0.join("offline.lrs");
    std::fs::write(&path, native(p)).unwrap();
    let mut service = crate::Service::default();
    let mut s = Session {
        id: open(&mut service, &path),
        service,
        temp,
    };
    s.call("simulation_open", json!({})).unwrap();
    let before = s.state();
    let graph = s
        .call(
            "simulation_explain",
            json!({"target":{"id":1,"port":0},"bits":[0]}),
        )
        .unwrap();
    let drive = &graph["nodes"][1];
    assert_eq!(drive["drive"], "E", "{graph}");
    assert_eq!(drive["finding"], "plugin_fault");
    assert_eq!(drive["stop"], "opaque_plugin");
    assert!(drive["fault"].is_string());
    let short = s
        .call(
            "simulation_explain",
            json!({"target":{"id":1,"port":0},"bits":[0],"detail":"summary"}),
        )
        .unwrap();
    assert_eq!(short["boundaries"][0]["stop"], "opaque_plugin");
    assert_eq!(short["boundaries"][0]["fault"], drive["fault"]);
    assert_eq!(short["findings"][0]["finding"], "plugin_fault");
    assert_eq!(short["findings"][0]["fault"], drive["fault"]);
    assert_eq!(s.state(), before);
}
