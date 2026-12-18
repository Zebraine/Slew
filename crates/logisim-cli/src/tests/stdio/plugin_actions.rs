use super::{
    Client,
    action_project::{plugin_tool, register_file},
};
use logisim_core::{Component, Kind, Point, Project};
use serde_json::{Value, json};
use std::fs;

#[test]
fn keyboard_events_drive_held_and_queue_signals_in_both_modes() {
    let (source, tool) = plugin_tool("input", "keyboard");
    let mut project = Project::default();
    project.plugin_sources.push(source);
    let keyboard = Component::from_plugin(tool, Point::new(100, 100));
    let child = project.add("child".into()).unwrap();
    project
        .circuit_mut(child)
        .unwrap()
        .circuit
        .add_component(keyboard.clone());
    let instance = project.instance(child, Point::new(500, 100)).unwrap();
    let circuit = &mut project.main_circuit_mut().circuit;
    let ports = keyboard.ports();
    circuit.add_component(keyboard);
    circuit.add_component(Component::new(Kind::Probe, ports[3])); // held
    circuit.add_component(Component::new(Kind::Probe, ports[8])); // count
    circuit.add_component(instance);
    logisim_file::native::IdentityAssignments::default()
        .complete(&mut project)
        .unwrap();
    let path = std::env::temp_dir().join(format!(
        "cli-keyboard-{:016x}.lrs",
        getrandom::u64().unwrap()
    ));
    let bytes = logisim_file::serialize_native(&project).unwrap();
    fs::write(&path, &bytes).unwrap();

    for mode in ["stable", "event"] {
        let mut client = Client::start(&["serve"]);
        let mut call = |tool: &str, args: Value| client.tool(tool, args);
        let session = call("project_open", json!({"path":path}))["data"]["session_id"].clone();
        let args = json!({"session":session});
        let snapshot = call("project_snapshot", args.clone());
        let circuits = &snapshot["data"]["circuits"];
        let root = &circuits[0]["components"][0];
        let nested = &circuits[1]["components"][0];
        let event = |target: &Value, argument: &str| {
            json!({
                "session":session,"agent_id":target["agent_id"],"action":root["tool"]["keyboard"]["action"],"argument":argument
            })
        };
        let signals = |state: &Value, held: u8, count: u8| {
            assert_eq!(state["probes"][0]["value"]["number"], held, "{state}");
            assert_eq!(state["probes"][1]["value"]["number"], count, "{state}");
            assert_eq!(state["ticks"], 0);
            assert!(state["error"].is_null());
        };
        let initial = call("simulation_open", json!({"session":session,"mode":mode}));
        assert_eq!(initial["data"]["engine"], mode, "{initial}");
        signals(&initial["data"], 0, 0);

        let action = "simulation_plugin_action";
        let press = r#"{"key":"ArrowUp","pressed":true,"type":"key"}"#;
        let release = r#"{"type":"key","key":"ArrowUp","pressed":false}"#;
        let clear = r#"{"type":"release_all"}"#;
        let suite = call(
            "simulation_test",
            json!({"session":session,"circuit":"child","steps":[
                {"plugin_action":{"target":nested["agent_id"],"action":"key","argument":press}},
                {"assert":{"target":{"id":1,"port":3},"op":"eq","value":1}}
            ]}),
        );
        assert_eq!(suite["data"]["passed"], true, "{suite}");
        let down = call(action, event(root, press));
        assert_eq!(down["data"]["changed"], true);
        signals(&down["data"]["state"], 1, 1);
        assert_eq!(call(action, event(root, press))["data"]["changed"], false);
        signals(&call(action, event(root, release))["data"]["state"], 0, 2);

        let paused = call(
            "simulation_set_enabled",
            json!({"session":session,"enabled":false}),
        );
        let queued = call(action, event(root, press));
        let pending = &queued["data"]["state"];
        assert_eq!(pending["enabled"], false);
        assert_eq!(pending["steps"], paused["data"]["state"]["steps"]);
        assert!(pending["pending_count"].as_u64().unwrap() > 0);
        signals(pending, 0, 2);
        for bad in [
            "",
            "{",
            r#"{"type":"other"}"#,
            r#"{"type":"text","text":"a"}"#,
            r#"{"type":"special","key":"Tab"}"#,
            r#"{"type":"ctrl","key":"S"}"#,
            r#"{"type":"release_all","pressed":true}"#,
            r#"{"type":"key","key":"ArrowUp","pressed":true,"extra":0}"#,
            r#"{"type":"key","key":"Escape","pressed":true}"#,
            r#"{"type":"key","key":{"ArrowUp":null},"pressed":true}"#,
            r#"{"type":"key","key":"ArrowUp","pressed":1}"#,
            r#"{"type":"key","key":"ArrowUp","pressed":true,"pressed":false}"#,
        ] {
            let rejected = call(action, event(root, bad));
            assert_eq!(
                rejected["error"]["code"], "invalid_argument",
                "{bad}: {rejected}"
            );
        }
        assert_eq!(
            call(action, event(nested, clear))["error"]["code"],
            "invalid_plugin_target"
        );
        assert_eq!(&call("simulation_state", args.clone())["data"], pending);
        let settled = call("simulation_settle", args.clone());
        assert_eq!(settled["data"]["state"]["pending_count"], 0);
        signals(&settled["data"]["state"], 1, 3);
        call(
            "simulation_set_enabled",
            json!({"session":session,"enabled":true}),
        );
        signals(&call(action, event(root, clear))["data"]["state"], 0, 0);
        signals(&call(action, event(root, press))["data"]["state"], 1, 1);
        signals(&call("simulation_reset", args)["data"]["state"], 0, 0);
        client.finish();
    }
    assert_eq!(fs::read(&path).unwrap(), bytes);
    fs::remove_file(path).unwrap();
}

#[test]
fn root_plugin_actions_report_execution_errors() {
    let dir = std::env::temp_dir().join(format!("cli-action-{:016x}", getrandom::u64().unwrap()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("registers.circ");
    let xml = logisim_file::serialize(&register_file()).unwrap();
    fs::write(&path, &xml).unwrap();
    let root = dir.to_str().unwrap();
    let mut cli = Client::start(&["--root", root, "serve"]);
    let session = cli.data("project_open", json!({"path":"registers.circ"}))["session_id"].clone();
    for (tool, mut args, expected_error) in [
        (
            "simulation_plugin_action",
            json!({"id":1,"action":"write"}),
            Some("simulation_not_open"),
        ),
        ("simulation_open", json!({}), None),
        (
            "simulation_plugin_action",
            json!({"id":1,"agent_id":null,"action":"write","argument":"1 DEADBEEF"}),
            None,
        ),
        (
            "simulation_plugin_action",
            json!({"agent_id":"c-00000000000000000000000000000042","action":"write","argument":"1 D"}),
            None,
        ),
        (
            "simulation_plugin_action",
            json!({"id":1,"action":"go"}),
            Some("invalid_action"),
        ),
        (
            "simulation_plugin_action",
            json!({"action":"write"}),
            Some("invalid_arguments"),
        ),
        (
            "simulation_plugin_action",
            json!({"id":1,"agent_id":"c-00000000000000000000000000000042","action":"write"}),
            Some("invalid_arguments"),
        ),
        // The ABI receives an empty string for an omitted argument. The course plugin rejects it at execution.
        (
            "simulation_plugin_action",
            json!({"id":1,"action":"write"}),
            Some("plugin_error"),
        ),
        ("simulation_reset", json!({}), None),
    ] {
        args["session"] = session.clone();
        let response = cli.tool(tool, args);
        assert_eq!(response["ok"], expected_error.is_none(), "{response}");
        assert_eq!(response["error"]["code"].as_str(), expected_error);
    }
    cli.finish();
    assert_eq!(fs::read(&path).unwrap(), xml.as_bytes());
    fs::remove_dir_all(dir).unwrap();
}
