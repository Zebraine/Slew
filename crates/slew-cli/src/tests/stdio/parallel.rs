//! Pipelined JSON calls over real pipes.
use super::{Client, tool_error};
use serde_json::json;
use std::path::Path;

#[test]
fn failed_open_releases_reservation_and_close_frees_the_sixty_fourth_slot() {
    let mut c = Client::start(&["serve", "--jobs", "4"]);
    let (modules, project) = super::action_project::register_file();
    let path = modules.write("register-file.lrs", &super::memory_project::native(project));
    assert_eq!(
        tool_error(&c.tool(
            "project_open",
            json!({"path":path.with_extension("missing.lrs")})
        ))["code"],
        "not_found"
    );
    for _ in 0..65 {
        c.send(json!({"tool":"project_open","arguments":{"path":path}}));
    }
    let mut sessions = std::collections::BTreeSet::new();
    let mut rejected = 0;
    for _ in 0..65 {
        let v = c.read();
        if v["ok"] == false {
            assert_eq!(tool_error(&v)["code"], "session_limit");
            rejected += 1;
        } else {
            assert!(sessions.insert(v["data"]["session_id"].as_str().unwrap().to_owned()));
        }
    }
    assert_eq!((sessions.len(), rejected), (64, 1));
    // Keep a live plugin VM in every slot before closing any of the sessions.
    for session in &sessions {
        let reply = c.tool("simulation_open", json!({"session":session}));
        let state = &reply["data"];
        assert_eq!(state["plugins"][0]["status"], "loaded");
        assert_eq!(state["diagnostics"], json!([]));
    }
    assert_eq!(
        tool_error(&c.tool("project_create", json!({"path":"test.lrs"})))["code"],
        "session_limit"
    );
    let source = sessions.last().unwrap();
    assert_eq!(
        tool_error(&c.tool("simulation_fork", json!({"session":source})))["code"],
        "session_limit"
    );
    assert_eq!(
        c.tool(
            "project_close",
            json!({"session":sessions.first().unwrap()})
        )["ok"],
        true
    );
    assert_eq!(
        tool_error(&c.tool(
            "simulation_fork",
            json!({"session":source,"checkpoint":"absent"})
        ))["code"],
        "invalid_checkpoint"
    );
    assert_eq!(
        c.tool("simulation_fork", json!({"session":source}))["ok"],
        true
    );
    assert_eq!(
        tool_error(&c.tool("project_open", json!({"path":path})))["code"],
        "session_limit"
    );
    c.finish();
}

#[test]
fn idless_cli_pipeline_replies_in_command_order() {
    let mut c = Client::start(&["serve"]);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/counter.lrs");
    c.send(json!({"tool":"project_open","arguments":{"path":path}}));
    let session = c.read()["data"]["session_id"].clone();
    for tool in [
        "simulation_open",
        "simulation_tick",
        "simulation_state",
        "simulation_reset",
        "simulation_state",
        "project_close",
    ] {
        c.send(json!({"tool":tool,"arguments":{"session":session}}));
    }
    assert_eq!(c.read()["data"]["opened"], true);
    assert_eq!(c.read()["data"]["action"], "tick");
    assert_eq!(c.read()["data"]["ticks"], 1);
    assert_eq!(c.read()["data"]["action"], "reset");
    assert_eq!(c.read()["data"]["ticks"], 0);
    assert_eq!(c.read()["data"]["closed"], true);
    c.finish();
}

#[test]
fn parallel_cli_publishes_ids_promptly_then_drains_in_line_order() {
    use std::io::Write;
    let mut cli = Client::start(&["serve", "--jobs", "4"]);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/counter.lrs");
    cli.send(json!({"tool":"project_open","arguments":{"path":path}}));
    let first = cli.read()["data"]["session_id"].clone();
    assert!(first.is_string());
    cli.send(json!({"tool":"simulation_open","arguments":{"session":first}}));
    cli.send(json!({"tool":"simulation_tick","arguments":{"session":first}}));
    cli.send(json!({"tool":"simulation_fork","arguments":{"session":first}}));
    assert_eq!(cli.read()["data"]["ticks"], 0);
    assert_eq!(cli.read()["data"]["state"]["ticks"], 1);
    let fork = cli.read();
    assert_eq!(fork["data"]["ticks"], 1, "{fork}");
    let second = fork["data"]["session_id"].clone();
    cli.send(
        json!({"tool":"simulation_run","arguments":{"session":first,"ticks":1024,"watch":[3]}}),
    );
    cli.send(json!({"tool":"simulation_checkpoint","arguments":{"session":first}}));
    writeln!(cli.process.stdin.as_mut().unwrap(), "bad-json").unwrap();
    cli.send(json!({"tool":"simulation_batch","arguments":{"session":second,"cases":[{"steps":[{"tick":{}}]}]}}));
    cli.send(
        json!({"tool":"project_open","arguments":{"path":path.with_extension("missing.lrs")}}),
    );
    cli.send(json!({"tool":"settings_catalog","arguments":{}}));
    for _ in 0..36 {
        for session in [&second, &first] {
            cli.send(json!({"tool":"simulation_run","arguments":{"session":session,"watch":[3]}}));
        }
    }
    cli.send(json!({"tool":"project_close","arguments":{"session":first}}));
    cli.send(json!({"tool":"simulation_state","arguments":{"session":first}}));
    cli.send(json!({"tool":"project_close","arguments":{"session":second}}));
    drop(cli.process.stdin.take());
    assert_eq!(cli.read()["data"]["ticks"], 1025);
    assert_eq!(cli.read()["data"]["checkpoint_id"], "ckpt-1");
    assert_eq!(cli.read()["error"]["code"], "invalid_json");
    assert_eq!(cli.read()["data"]["passed_count"], 1);
    assert_eq!(cli.read()["error"]["code"], "not_found");
    assert_eq!(cli.read()["ok"], true);
    for i in 1..=36 {
        for (session, offset) in [(&second, 1), (&first, 1025)] {
            let reply = cli.read();
            assert_eq!(&reply["data"]["session_id"], session, "{reply}");
            assert_eq!(reply["data"]["ticks"], i + offset);
        }
    }
    assert_eq!(cli.read()["data"]["session_id"], first);
    assert_eq!(cli.read()["error"]["code"], "unknown_session");
    assert_eq!(cli.read()["data"]["session_id"], second);
    cli.finish();
}
