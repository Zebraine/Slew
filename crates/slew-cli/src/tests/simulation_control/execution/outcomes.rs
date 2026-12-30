use super::{COUNTER, Session, component, memory_project, native, open_project, session};
use crate::tests::simulation_control::action_project::register_file;
use serde_json::{Value, json};
use slew_core::{Kind, Point, Project};

fn outcome(data: &Value) {
    assert!(data.get("error").is_none() && data.get("failure").is_none());
    assert_eq!(data.get("fault"), Some(&Value::Null));
    let report = &data["report"];
    for key in [
        "batches",
        "evaluations",
        "instances",
        "inlined_instances",
        "compiled_nodes",
        "folded_nodes",
        "state_samples",
        "sampled_components",
        "evaluated_plugins",
        "sampled_plugins",
        "evaluated_memories",
        "pending_count",
    ] {
        assert!(report[key].is_u64(), "{key}: {data}");
    }
    assert_eq!(report["pending"], report["pending_count"] != 0);
    assert_eq!(report["settled"], report["pending_count"] == 0);
    assert_eq!(report["limited"], false);
}

#[test]
fn w8_projection_and_checkpoint_reports_retain_the_committed_boundary() {
    let mut s = open_project(&memory_project());
    for (tool, mut args) in [
        ("simulation_open", json!({})),
        ("simulation_state", json!({})),
        ("simulation_state", json!({"watch":["Left/Clk"]})),
        ("simulation_step", json!({})),
        ("simulation_settle", json!({})),
        ("simulation_tick", json!({})),
        ("simulation_set_enabled", json!({"enabled":false})),
        ("simulation_reset", json!({})),
        ("simulation_set_enabled", json!({"enabled":true})),
        (
            "simulation_memory_write",
            json!({"label":"Data","path":["Left"],"words":[3]}),
        ),
    ] {
        args["report"] = true.into();
        let data = s.call(tool, args).unwrap();
        outcome(&data);
        if let Some(state) = data.get("state") {
            assert_eq!(state.get("fault"), Some(&Value::Null));
            assert!(state.get("error").is_none() && state.get("failure").is_none());
        }
    }
    let run = s.call("simulation_run", json!({"ticks":3})).unwrap();
    outcome(&run);
    let saved = s
        .call("simulation_checkpoint", json!({"report":true}))
        .unwrap();
    outcome(&saved);
    assert_eq!(saved["report"], run["report"]);
    s.act("simulation_reset", json!({}));
    let restored = s
        .call(
            "simulation_restore",
            json!({"checkpoint":saved["checkpoint_id"],"report":true}),
        )
        .unwrap();
    outcome(&restored);
    assert_eq!(restored["report"], run["report"]);
    assert_eq!(restored["ticks"], 3);
    let fork = s
        .call(
            "simulation_fork",
            json!({"checkpoint":saved["checkpoint_id"]}),
        )
        .unwrap();
    assert_eq!(fork["report"], run["report"]);
}

#[test]
fn w8_deadline_error_carries_scoped_state_samples_and_waveform() {
    let mut s = session(&memory_project());
    let until = json!({"all":[{"target":"Clk","op":"is_known"},{"target":"Clk","op":"has_e"}]});
    for args in [
        json!({"until":until}),
        json!({"state_scope":"root"}),
        json!({"include_state":false,"state_scope":"selected"}),
        json!({"require_match":false}),
        json!({"require_match":true}),
    ] {
        assert_eq!(
            s.call("simulation_run", args).unwrap_err().code,
            "invalid_arguments"
        );
    }
    let error = s.call("simulation_run",json!({"ticks":3,"until":until,"path":["Left"],"watch":["Clk"],
        "trace_window":2,"sample_every":1,"include_state":true,"observe":{"issues":["x"]},"vcd":{"output":"deadline.vcd"}})).unwrap_err();
    assert_eq!(error.code, "deadline_expired");
    let data = &error.details;
    outcome(data);
    assert_eq!(data["ticks"], 3);
    assert_eq!(data["ticks_advanced"], 3);
    assert_eq!(data["deadline"]["matched_leaves"], json!([0]));
    assert_eq!(data["deadline"]["leaves"][1]["matched"], false);
    assert_eq!(data["deadline"]["require_match"], true);
    assert_eq!(data["deadline"]["expired"], true);
    assert_eq!(data["stop_reason"], "tick_limit");
    assert!(data.get("matched_condition").is_none());
    assert_eq!(data["state"]["circuit"]["name"], "Bank");
    assert_eq!(data["state"]["path"], data["path"]);
    assert_eq!(data["trace"].as_array().unwrap().len(), 3);
    assert_eq!(data["recent_trace"][0]["tick"], 2);
    assert_eq!(data["watch"][0]["number"], 1);
    assert_eq!(
        data["observation"]["returned"],
        data["issues"].as_array().unwrap().len()
    );
    assert_eq!(data["vcd"]["samples"], 4);
    assert!(s.temp.0.join("deadline.vcd").is_file());
    let optional = s
        .call(
            "simulation_run",
            json!({"ticks":0,"until":until,"require_match":false,"path":["Left"],
        "include_state":true,"state_scope":"root"}),
        )
        .unwrap();
    assert_eq!(optional["ticks"], 3);
    assert_eq!(optional["ticks_advanced"], 0);
    assert_eq!(optional["stop_reason"], "tick_limit");
    assert_eq!(optional["deadline"]["expired"], true);
    assert_eq!(optional["deadline"]["require_match"], false);
    assert_eq!(optional["state"], s.state());
    assert!(optional.get("matched_condition").is_none());
    assert!(optional["pins"].is_array() && optional["probes"].is_array());
}

#[test]
fn w8_test_and_batch_enforce_deadlines_and_preserve_explanations() {
    let mut s = session(COUNTER);
    let run = json!({"run":{"ticks":1,"until":{"target":3,"op":"has_e"}}});
    let mut spec = json!({"explain_on_failure":true,"steps":[run,{"tick":{}}],"report":true});
    let failed = s.call("simulation_test", spec.clone()).unwrap();
    assert_eq!(failed["passed"], false);
    assert_eq!(failed["steps"], 1);
    assert_eq!(failed["failure"]["deadline"]["require_match"], true);
    assert!(failed["failure"]["explanation"]["nodes"].is_array());
    assert_eq!(failed["fault"], Value::Null);
    assert!(failed["report"]["settled"].as_bool().unwrap());
    let mut optional = spec.clone();
    optional["steps"][0]["run"]["require_match"] = false.into();
    let batch = s
        .call(
            "simulation_batch",
            json!({"cases":[spec,optional],"observe":{"issues":["x"]}}),
        )
        .unwrap();
    assert_eq!(batch["cases"][0]["failure"], failed["failure"]);
    let pass = &batch["cases"][1];
    assert_eq!(pass["passed"], true);
    assert_eq!(pass["ticks"], 2);
    assert_eq!(pass["deadlines"][0]["expired"], true);
    assert_eq!(pass["deadlines"][0]["require_match"], false);
    assert!(pass["issues"].is_array());
    for require in [false, true] {
        spec["steps"][0] = json!({"run":{"ticks":1,"require_match":require}});
        for (tool, args) in [
            ("simulation_test", spec.clone()),
            ("simulation_batch", json!({"cases":[spec]})),
        ] {
            let error = s.call(tool, args).unwrap_err();
            assert_eq!(error.code, "invalid_arguments");
            assert_eq!(error.details["step_index"], 0);
        }
    }
}

#[test]
fn w8_plugin_fault_survives_test_batch_and_checkpoint_errors_until_restore() {
    let (_modules, project) = register_file();
    let mut s = session(&native(project));
    let saved = s
        .call("simulation_checkpoint", json!({"report":true}))
        .unwrap();
    let command = json!({"action":"write","argument":"0 FF","id":1});
    let failure = s.call("simulation_plugin_action", command).unwrap_err();
    assert_eq!(failure.code, "plugin_error");
    let fault = &failure.details["fault"];
    assert_eq!(fault["reason"], "plugin");
    assert_eq!(fault["component"], 1);
    for request in [json!({}), json!({"watch":[{"id":1,"port":0}]})] {
        let result = s.call("simulation_state", request).unwrap();
        assert_eq!(result["fault"], *fault);
        assert_eq!(result["report"], failure.details["report"]);
        assert!(result.get("failure").is_none() && result.get("error").is_none());
    }
    let spec = json!({"steps":[{"plugin_action":{"target":1,"action":"write","argument":"0 FF"}}]});
    let error = s.call("simulation_test", spec.clone()).unwrap_err();
    let batch = s.call("simulation_batch", json!({"cases":[spec]})).unwrap();
    let case = &batch["cases"][0];
    assert_eq!(case["status"], "error");
    assert_eq!(case["error"]["details"], error.details);
    assert_eq!(error.details["fault"], *fault);
    assert!(error.details["report"]["batches"].is_number());
    for tool in ["simulation_checkpoint", "simulation_fork"] {
        let pending = s.call(tool, json!({})).unwrap_err();
        assert_eq!(pending.code, "not_settled");
        assert_eq!(pending.details["fault"], *fault);
        assert_eq!(pending.details["report"], failure.details["report"]);
    }
    let restored = s
        .call(
            "simulation_restore",
            json!({"checkpoint":saved["checkpoint_id"],"report":true}),
        )
        .unwrap();
    assert_eq!(restored["fault"], Value::Null);
    assert_eq!(restored["report"], saved["report"]);
    assert!(s.state()["fault"].is_null());
}

fn continuation(s: &mut Session) -> Value {
    let mut obs = json!({"issues":["x","e"],"limit":1,"scope":"subtree"});
    let page = s.call("simulation_state", json!({"observe":obs})).unwrap();
    obs["cursor"] = page["observation"]["next_cursor"].as_str().unwrap().into();
    obs
}

#[test]
fn w8_cursor_binds_session_generation_scope_filter_and_offset() {
    let mut p = Project::default();
    let child = p.add("Child".into()).unwrap();
    let mut u = p.instance(child, Point::new(400, 0)).unwrap();
    u.label = "U".into();
    let c = &mut p.main_circuit_mut().circuit;
    c.add_component(component(Kind::Pin, 0, 0));
    c.add_component(component(Kind::Clock, 50, 0));
    for i in 1..4 {
        c.add_component(component(Kind::Led, 100 * i, 0));
    }
    c.add_component(u);
    let mut s = session(&native(p));
    let page = continuation(&mut s);
    let token = &page["cursor"];
    for args in [
        json!({"observe":page,"path":["U"]}),
        json!({"observe":{"issues":["x"],"cursor":token,"scope":"subtree"}}),
        json!({"observe":{"issues":["x","e"],"cursor":token}}),
        json!({"observe":{"issues":["x","e"],"scope":"subtree","cursor":token.as_str().unwrap().replacen("1.","2.",1)}}),
        json!({"observe":{"issues":["x"],"cursor":"bad-token"}}),
        json!({"observe":{"issues":["x"],"offset":0}}),
    ] {
        assert_eq!(
            s.call("simulation_state", args).unwrap_err().code,
            "invalid_arguments"
        );
    }
    let fork = s.call("simulation_fork", json!({})).unwrap();
    let wrong = crate::Request::from_arguments(
        "simulation_state",
        json!({"session":fork["session_id"],"observe":page}),
    )
    .unwrap();
    assert_eq!(s.service.call(wrong).unwrap_err().code, "invalid_arguments");
    let saved = s.call("simulation_checkpoint", json!({})).unwrap();
    let restore = json!({"checkpoint":saved["checkpoint_id"]});
    let mutations = [
        ("simulation_restore", restore),
        ("simulation_reset", json!({})),
        ("simulation_set_enabled", json!({"enabled":false})),
        ("simulation_set_input", json!({"id":1,"value":1})),
        ("simulation_step", json!({})),
        ("simulation_set_input", json!({"id":1,"value":0})),
        ("simulation_settle", json!({})),
        ("simulation_tick", json!({})),
        ("simulation_run", json!({"ticks":1})),
    ];
    for (tool, mut args) in mutations
        .iter()
        .cloned()
        .chain([("simulation_plugin_action", json!({"id":1,"action":"test"}))])
    {
        args["observe"] = page.clone();
        assert_eq!(
            s.call(tool, args).unwrap_err().code,
            "invalid_arguments",
            "{tool}"
        );
    }
    s.act("simulation_step", json!({}));
    s.act("simulation_set_input", json!({"id":1,"value":0}));
    assert_eq!(
        s.call("simulation_state", json!({"observe":page})).unwrap()["observation"]["returned"],
        1
    );
    for (tool, args) in mutations {
        let page = continuation(&mut s);
        let result = s.call(tool, args).unwrap();
        assert_eq!(
            s.call("simulation_state", json!({"observe":page}))
                .unwrap_err()
                .code,
            "invalid_arguments",
            "{tool} {result}"
        );
    }
}

#[test]
fn catalog_validator_rejects_invalid_bytes_before_guest_execution() {
    let (_modules, source, tool) =
        super::super::action_project::plugin_tool(slew_plugin_fixtures::text_io(), "ext_keyboard");
    let mut project = slew_core::Project::default();
    let mut service = crate::Service::default();
    let catalog = service
        .call(crate::Request::ComponentCatalog {
            kind: None,
            compact: false,
            wasm: Some(source.path.clone().into()),
        })
        .unwrap();
    let keyboard = catalog["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "ext_keyboard")
        .unwrap();
    assert_eq!(
        keyboard["actions"][1]["validator"],
        json!({"type":"hex_bytes","max_bytes":255,"allow_whitespace":true})
    );
    assert!(
        keyboard["registers"][0]["side_effects"]
            .as_str()
            .unwrap()
            .contains("pop")
    );
    project.plugin_sources.push(source);
    let id = project
        .main_circuit_mut()
        .circuit
        .add_component(slew_core::Component::from_plugin(
            tool,
            slew_core::Point::ZERO,
        ));
    let mut s = session(&native(project));
    let before = s.state();
    let command = |arg: &str| json!({"id":id,"action":"keys_hex","argument":arg});
    for arg in ["zz", "F", &"AA".repeat(256)] {
        let e = s
            .call("simulation_plugin_action", command(arg))
            .unwrap_err();
        assert_eq!(e.code, "invalid_argument");
        assert_eq!(e.details["field_path"], "argument");
        assert_eq!(e.details["enabled"], true);
        assert_eq!(e.details.get("fault"), Some(&Value::Null));
        assert_eq!(s.state(), before);
    }
    let valid = s.act("simulation_plugin_action", command("41 0A"));
    for k in ["enabled", "fault", "pending_count", "settled"] {
        assert_eq!(valid.get(k), valid["state"].get(k));
    }
    assert_eq!(valid["enabled"], true);
}
