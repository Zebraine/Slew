//! Pipelined calls over real pipes. A client correlates unrelated lanes by ID.
use super::{Client, tool_error};
use serde_json::{Value, json};
use std::path::Path;

fn send(c: &mut Client, id: u64, name: &str, arguments: Value) {
    c.send(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}}));
}

#[test]
fn pipelined_ticks_validation_close_and_eof_keep_each_sessions_order() {
    let mut c = Client::start(&["mcp"]);
    c.initialize("2025-11-25");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/agent/counter.lrs");
    let sessions: Vec<_> = (0..2)
        .map(|_| {
            c.tool("project_open", json!({"path":path}))["result"]["structuredContent"]["data"]
                    ["session_id"]
                    .clone()
        })
        .collect();
    for (index, tool) in [
        "simulation_open",
        "simulation_tick",
        "project_patch",
        "simulation_state",
        "simulation_tick",
        "project_close",
        "simulation_state",
    ]
    .iter()
    .enumerate()
    {
        for (lane, session) in sessions.iter().enumerate() {
            send(
                &mut c,
                (2 * index + lane) as u64,
                tool,
                json!({"session":session}),
            );
        }
    }
    drop(c.process.stdin.take());
    let mut positions = [0usize; 2];
    for _ in 0..14 {
        let v = c.read();
        let id = v["id"].as_u64().unwrap() as usize;
        let lane = id % 2;
        let index = id / 2;
        assert_eq!(positions[lane], index);
        positions[lane] += 1;
        let data = &v["result"]["structuredContent"]["data"];
        match index {
            2 => assert_eq!(tool_error(&v)["code"], "invalid_arguments"),
            6 => assert_eq!(tool_error(&v)["code"], "unknown_session"),
            _ => {
                assert_eq!(data["session_id"], sessions[lane]);
                match index {
                    0 => assert_eq!(data["wasm_engine"], "wasmtime"),
                    1 | 4 => assert_eq!(data["state"]["ticks"], if index == 1 { 1 } else { 2 }),
                    3 => assert_eq!(data["ticks"], 1),
                    5 => assert_eq!(data["closed"], true),
                    _ => unreachable!(),
                }
            }
        }
    }
    assert_eq!(positions, [7, 7]);
    c.finish();
}

#[test]
fn failed_open_releases_reservation_and_close_frees_the_sixty_fourth_slot() {
    let mut c = Client::start(&["mcp"]);
    c.initialize("2025-11-25");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/agent/register-file.lrs");
    assert_eq!(
        tool_error(&c.tool(
            "project_open",
            json!({"path":path.with_extension("missing")})
        ))["code"],
        "not_found"
    );
    for id in 0..65 {
        send(&mut c, id, "project_open", json!({"path":path}));
    }
    let mut sessions = std::collections::BTreeSet::new();
    let mut rejected = 0;
    for _ in 0..65 {
        let v = c.read();
        if v["result"]["isError"] == true {
            assert_eq!(tool_error(&v)["code"], "session_limit");
            rejected += 1;
        } else {
            assert!(
                sessions.insert(
                    v["result"]["structuredContent"]["data"]["session_id"]
                        .as_str()
                        .unwrap()
                        .to_owned()
                )
            );
        }
    }
    assert_eq!((sessions.len(), rejected), (64, 1));
    // Keep a live plugin VM in every slot before closing any of the sessions.
    for session in &sessions {
        let reply = c.tool("simulation_open", json!({"session":session}));
        let state = &reply["result"]["structuredContent"]["data"];
        assert_eq!(state["wasm_engine"], "wasmtime");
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
        )["result"]["isError"],
        false
    );
    assert_eq!(
        tool_error(&c.tool(
            "simulation_fork",
            json!({"session":source,"checkpoint":"absent"})
        ))["code"],
        "invalid_checkpoint"
    );
    assert_eq!(
        c.tool("simulation_fork", json!({"session":source}))["result"]["isError"],
        false
    );
    assert_eq!(
        tool_error(&c.tool("project_open", json!({"path":path})))["code"],
        "session_limit"
    );
    c.finish();
}

#[test]
fn idless_cli_pipeline_replies_in_command_order() {
    let mut c = Client::start(&["cli"]);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/agent/counter.lrs");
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
fn fork_observes_source_fifo_and_branches_run_concurrently() {
    let mut c = Client::start(&["mcp"]);
    c.initialize("2025-11-25");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/agent/counter.lrs");
    let parent = c.tool("project_open",json!({"path":path}))["result"]["structuredContent"]["data"]["session_id"].clone();
    for (id, tool) in [
        "simulation_open",
        "simulation_tick",
        "simulation_fork",
        "simulation_tick",
    ]
    .iter()
    .enumerate()
    {
        send(&mut c, id as u64, tool, json!({"session":parent}));
    }
    let mut child = Value::Null;
    for i in 0..4 {
        let reply = c.read();
        assert_eq!(reply["id"], i);
        assert_eq!(reply["result"]["isError"], false, "{reply}");
        let data = &reply["result"]["structuredContent"]["data"];
        if i == 2 {
            child = data["session_id"].clone();
            assert_eq!(data["parent_session_id"], parent);
            assert_eq!(data["ticks"], 1);
        }
    }
    assert_ne!(child, parent);
    send(
        &mut c,
        5,
        "simulation_run",
        json!({"session":child,"ticks":21}),
    );
    send(
        &mut c,
        6,
        "simulation_run",
        json!({"session":parent,"ticks":10}),
    );
    send(
        &mut c,
        7,
        "simulation_state",
        json!({"session":child,"watch":[3]}),
    );
    send(
        &mut c,
        8,
        "simulation_state",
        json!({"session":parent,"watch":[3]}),
    );
    let mut seen = [false; 4];
    for _ in 0..4 {
        let reply = c.read();
        let index = reply["id"].as_u64().unwrap() as usize - 5;
        if index >= 2 {
            assert!(seen[index - 2]);
        }
        assert!(!std::mem::replace(&mut seen[index], true));
        let data = &reply["result"]["structuredContent"]["data"];
        let (session, ticks) = if index.is_multiple_of(2) {
            (&child, 22)
        } else {
            (&parent, 12)
        };
        assert_eq!(&data["session_id"], session);
        assert_eq!(data["ticks"], ticks);
    }
    send(&mut c, 9, "project_close", json!({"session":parent}));
    send(&mut c, 10, "simulation_fork", json!({"session":parent}));
    assert_eq!(c.read()["id"], 9);
    assert_eq!(tool_error(&c.read())["code"], "unknown_session");
    c.finish();
}

#[test]
fn parallel_cli_publishes_ids_promptly_then_drains_in_line_order() {
    use std::io::Write;
    let mut cli = Client::start(&["cli", "--jobs", "4"]);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/agent/counter.lrs");
    cli.send(json!(["project", "open", "--path", path]));
    let first = cli.read()["data"]["session_id"].clone();
    assert!(first.is_string());
    cli.send(json!(["simulation", "open", "--session", first]));
    cli.send(json!(["simulation", "tick", "--session", first]));
    cli.send(json!(["simulation", "fork", "--session", first]));
    assert_eq!(cli.read()["data"]["ticks"], 0);
    assert_eq!(cli.read()["data"]["state"]["ticks"], 1);
    let fork = cli.read();
    assert_eq!(fork["data"]["ticks"], 1, "{fork}");
    let second = fork["data"]["session_id"].clone();
    cli.send(json!([
        "simulation",
        "run",
        "--session",
        first,
        "--ticks",
        "1024",
        "--watch",
        "[3]"
    ]));
    cli.send(json!(["simulation", "checkpoint", "--session", first]));
    writeln!(cli.process.stdin.as_mut().unwrap(), "bad-json").unwrap();
    cli.send(json!([
        "simulation",
        "batch",
        "--session",
        second,
        "--cases",
        r#"[{"steps":[{"tick":{}}]}]"#
    ]));
    cli.send(json!([
        "project",
        "open",
        "--path",
        path.with_extension("missing")
    ]));
    cli.send(json!(["settings", "catalog"]));
    for _ in 0..36 {
        for session in [&second, &first] {
            cli.send(json!({"tool":"simulation_run","arguments":{"session":session,"watch":[3]}}));
        }
    }
    cli.send(json!(["project", "close", "--session", first]));
    cli.send(json!(["simulation", "state", "--session", first]));
    cli.send(json!(["project", "close", "--session", second]));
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
