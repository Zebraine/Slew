//! Exercise the installed binary's framing and process-local sessions through OS pipes.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
};
const BIN: &str = env!("CARGO_BIN_EXE_slew-cli");

#[path = "stdio/batch.rs"]
mod batch;
#[path = "stdio/checkpoint.rs"]
mod checkpoint;
#[path = "../cli_app.rs"]
mod cli_app;
#[path = "stdio/combinational.rs"]
mod combinational;
#[path = "stdio/geometry.rs"]
mod geometry;
#[path = "stdio/identity.rs"]
mod identity;
#[path = "support/memory_project.rs"]
mod memory_project;
#[path = "stdio/parallel.rs"]
mod parallel;
#[path = "stdio/repositories.rs"]
mod repositories;
#[path = "stdio/rooted.rs"]
mod rooted;
#[path = "stdio/routing.rs"]
mod routing;
#[path = "stdio/scripting.rs"]
mod scripting;
#[path = "stdio/testbench.rs"]
mod testbench;

#[test]
fn runtime_probe_prints_the_standalone_packaging_record() {
    let output = Command::new(BIN)
        .arg("--print-plugin-runtime")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let cache = cfg!(target_os = "linux");
    assert_eq!(
        output.stdout,
        format!("{{\"abi\":5,\"private_disk_cache\":{cache}}}\n").as_bytes()
    );
}

struct Client {
    process: Child,
    output: BufReader<ChildStdout>,
}
impl Client {
    fn start(args: &[&str]) -> Self {
        let mut process = Command::new(BIN)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(process.stdout.take().unwrap());
        Self { process, output }
    }
    fn send(&mut self, mut v: Value) {
        if v.is_object() {
            v["protocol"] = 2.into();
        }
        self.send_raw(v)
    }
    fn send_raw(&mut self, v: Value) {
        writeln!(self.process.stdin.as_mut().unwrap(), "{v}").unwrap();
    }
    fn read(&mut self) -> Value {
        let mut line = String::new();
        assert!(
            self.output.read_line(&mut line).unwrap() > 0,
            "unexpected EOF"
        );
        serde_json::from_str(&line).unwrap()
    }
    fn tool(&mut self, tool: &str, arguments: Value) -> Value {
        self.send(json!({"tool":tool,"arguments":arguments}));
        self.read()
    }
    fn data(&mut self, tool: &str, arguments: Value) -> Value {
        let mut reply = self.tool(tool, arguments);
        assert_eq!(reply["ok"], true, "{tool}: {reply}");
        reply["data"].take()
    }
    fn finish(mut self) {
        drop(self.process.stdin.take());
        assert!(self.process.wait().unwrap().success());
    }
}

fn tool_error(reply: &Value) -> Value {
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(reply["protocol"], 2);
    reply["error"].clone()
}

fn command(args: &[&str]) -> Value {
    let output = Command::new(BIN).args(args).output().unwrap();
    let mut reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(output.status.success(), "{args:?}: {reply}");
    assert_eq!(reply["protocol"], 2);
    assert_eq!(reply["ok"], true);
    reply["data"].take()
}

#[test]
fn progressive_help_covers_every_command() {
    fn check(command: &clap::Command, path: &str, canonical: &str, seen: &mut Vec<String>) {
        let output = Command::new(BIN)
            .args(path.split_whitespace())
            .arg("--help")
            .output()
            .unwrap();
        let help = String::from_utf8(output.stdout).unwrap();
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{path}: {help}"
        );
        assert!(
            help.lines().any(|line| line
                .strip_prefix(&format!("Usage: {canonical}"))
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(' ')))
                && help.contains("Example"),
            "{path}: {help}"
        );
        if path == "render" {
            for option in [
                "--focus <JSON>",
                "--overlays <JSON>",
                "diagnostics",
                "highlight_nets",
            ] {
                assert!(help.contains(option), "{help}");
            }
        }
        for retired in [
            "--match auto",
            "--limit",
            "clear_wires",
            "facing_key",
            "--intent",
        ] {
            assert!(!help.contains(retired), "{path}: {help}");
        }
        seen.push(path.to_owned());
        for child in command.get_subcommands() {
            let canonical = format!("{canonical} {}", child.get_name());
            for name in std::iter::once(child.get_name()).chain(child.get_all_aliases()) {
                check(
                    child,
                    format!("{path} {name}").trim_start(),
                    &canonical,
                    seen,
                );
            }
        }
    }

    let mut seen = Vec::new();
    check(&cli_app::app(), "", "slew-cli", &mut seen);
    let mut expected = [
        "",
        "run",
        "python",
        "python sdk",
        "python stubs",
        "python api-index",
        "python init",
        "library",
        "library paths",
        "library list",
        "library install",
        "library remove",
        "library repo",
        "library repo list",
        "library repo add",
        "library repo remove",
        "library remote",
        "library pull",
        "library sync",
        "bundle",
        "bundle export",
        "bundle inspect",
        "bundle import",
        "inspect",
        "inspect file",
        "inspect catalog",
        "inspect geometry",
        "inspect netlist",
        "inspect check",
        "inspect metrics",
        "sim",
        "sim run",
        "sim inspect",
        "sim test",
        "sim truth-table",
        "sim equivalence",
        "sim equiv",
        "convert",
        "render",
        "serve",
        "config",
        "config catalog",
        "config get",
        "config patch",
    ];
    seen.sort();
    expected.sort();
    assert_eq!(seen, expected);
}

#[test]
fn serve_requires_request_objects_and_recovers_from_errors() {
    let mut client = Client::start(&["serve"]);
    client.send(json!(["settings", "catalog"]));
    assert_eq!(tool_error(&client.read())["code"], "invalid_arguments");
    assert_eq!(
        tool_error(&client.tool(
            "settings_patch",
            json!({"config":"path","dry_run":false,"ops":[["files.autosave",false]]})
        ))["code"],
        "invalid_arguments"
    );
    assert_eq!(
        client.data("settings_catalog", json!({})),
        command(&["config", "catalog"])
    );
    assert_eq!(
        client.data("component_catalog", json!({})),
        command(&["inspect", "catalog"])
    );
    client.finish();
}

#[test]
fn stateless_simulation_stops_and_records_the_matching_tick() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/counter.lrs");
    let data = command(&[
        "sim",
        "run",
        path.to_str().unwrap(),
        "--circuit",
        "Counter",
        "--ticks",
        "16",
        "--watch",
        "[3]",
        "--until",
        r#"{"target":3,"op":"eq","value":3}"#,
        "--sample-every",
        "1",
        "--include-state",
    ]);
    assert_eq!(data["stop_reason"], "condition_matched");
    assert_eq!(data["trace"][4]["values"], json!(["0011"]));
    assert_eq!(data["state"]["ticks"], 5);
    for field in ["mode", "engine", "wasm_engine", "fallback_reason"] {
        assert!(data.get(field).is_none());
        assert!(data["state"].get(field).is_none());
    }
}

#[test]
fn invalid_requests_leave_simulation_state_intact() {
    let path = std::env::temp_dir().join(format!(
        "cli-controls-{:016x}.lrs",
        getrandom::u64().unwrap()
    ));
    use slew_core::{Component, Kind, Point, Project};
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    let mut pin = Component::new(Kind::Pin, Point::new(10, 20));
    pin.pin.three_state = true;
    c.add_component(pin);
    c.add_component(Component::new(Kind::Clock, Point::new(100, 20)));
    std::fs::write(&path, memory_project::native(p)).unwrap();
    let mut cli = Client::start(&["serve"]);
    let a = cli.data("project_open", json!({"path":path}))["session_id"].clone();
    cli.data("simulation_open", json!({"session":a}));
    cli.data(
        "simulation_set_enabled",
        json!({"session":a,"enabled":false}),
    );
    cli.data(
        "simulation_set_input",
        json!({"session":a,"id":1,"value":1}),
    );
    cli.data("simulation_step", json!({"session":a}));
    cli.data("simulation_settle", json!({"session":a}));
    cli.data(
        "simulation_set_enabled",
        json!({"session":a,"enabled":true}),
    );
    cli.data(
        "simulation_set_input",
        json!({"session":a,"id":1,"unknown":true}),
    );
    cli.data("simulation_tick", json!({"session":a}));
    cli.data("simulation_reset", json!({"session":a}));
    let last = cli.data("simulation_state", json!({"session":a}));
    for args in [
        json!({"id":1}),
        json!({"value":1}),
        json!({"id":1,"value":1,"unknown":true}),
        json!({"id":1,"unknown":false}),
        json!({"id":1,"value":null}),
        json!({"id":1,"value":-1}),
        json!({"id":1,"value":4294967296u64}),
        json!({"id":1,"value":1,"path":[]}),
    ] {
        let mut args = args;
        args["session"] = a.clone();
        assert_eq!(
            tool_error(&cli.tool("simulation_set_input", args))["code"],
            "invalid_arguments"
        );
    }
    writeln!(cli.process.stdin.as_mut().unwrap(),r#"{{"protocol":2,"tool":"simulation_set_enabled","arguments":{{"session":{a},"enabled":false,"enabled":true}}}}"#).unwrap();
    assert_eq!(cli.read()["error"]["code"], "invalid_arguments");
    cli.send(json!({"tool":"simulation_state","arguments":{"session":a}}));
    assert_eq!(cli.read()["data"], last);
    cli.finish();
    std::fs::remove_file(path).unwrap();
}

fn catalog_modules() -> slew_plugin_fixtures::ModuleDir {
    let dir = slew_plugin_fixtures::ModuleDir::create();
    dir.write("input/input.wasm", slew_plugin_fixtures::keyboard());
    dir.write("course/course.wasm", slew_plugin_fixtures::registers());
    dir
}

#[test]
fn wasm_catalog_inspect_and_serve_return_matching_metadata_inside_root() {
    let modules = catalog_modules();
    let root = modules.path("input");
    let root = root.to_str().unwrap();
    let cli = Command::new(BIN)
        .args(["--root", root, "inspect", "catalog", "--wasm", "input.wasm"])
        .output()
        .unwrap();
    assert!(cli.status.success());
    let envelope: Value = serde_json::from_slice(&cli.stdout).unwrap();
    let mut m = Client::start(&["--root", root, "serve", "--jobs", "4"]);
    let reply = m.tool("plugin_catalog", json!({"path":"input.wasm"}));
    assert_eq!(reply, envelope);
    assert_eq!(reply["ok"], true);
    let plugin = &envelope["data"];
    assert_eq!(plugin["abi"], 5);
    assert_eq!(plugin["id"], "org.slew.input");
    let tool = &plugin["tools"][0];
    assert_eq!(tool["id"], "keyboard");
    assert_eq!(tool["bounds"], json!([[0, -20], [200, 100]]));
    assert_eq!(tool["size"], json!([200, 120]));
    assert_eq!(tool["properties"]["capacity"]["maximum"], 64);
    assert_eq!(tool["property_schema"]["capacity"]["type"], "string");
    assert!(!tool["ports"].as_array().unwrap().is_empty());
    assert_eq!(tool["actions"][0]["id"], "key");
    assert_eq!(tool["keyboard"]["action"], "key");
    assert!(tool["keyboard"].get("text").is_none());
    assert_eq!(
        tool["keyboard"]["keys"],
        json!(slew_core::plugin::api::interaction::Key::ALL)
    );
    assert!(tool.get("graphics").is_none());
    assert_eq!(
        tool_error(&m.tool("plugin_catalog", json!({"path":"../course/course.wasm"})))["code"],
        "path_outside_root"
    );
    m.finish();
}

#[path = "stdio/plugins.rs"]
mod plugins;

#[path = "support/action_project.rs"]
mod action_project;
#[path = "stdio/plugin_actions.rs"]
mod plugin_actions;

#[test]
fn shell_breakpoint_stop_and_reset_pulse_inspection() {
    use slew_core::{Component, Kind, Point, Project};
    let mut project = Project::default();
    let circuit = &mut project.main_circuit_mut().circuit;
    let mut reset = Component::new(Kind::ResetPulse, Point::ZERO);
    reset.label = "Boot".into();
    circuit.add_component(reset);
    let mut bp = Component::new(Kind::Breakpoint, Point::ZERO);
    bp.breakpoint.active_high = false;
    circuit.add_component(bp);
    let path = std::env::temp_dir().join(format!("pulse-{:016x}.lrs", getrandom::u64().unwrap()));
    std::fs::write(&path, memory_project::native(project)).unwrap();
    let file = path.to_str().unwrap();
    let stop = command(&["sim", "run", file, "--ticks", "10"]);
    assert_eq!(stop["stop_reason"], "breakpoint");
    assert_eq!(stop["ticks_advanced"], 2);
    assert_eq!(stop["fault"], Value::Null);
    assert_eq!(stop["breakpoint_hits"][0]["component"], 2);
    let full = command(&["sim", "run", file, "--ticks", "10", "--ignore-breakpoints"]);
    assert_eq!(full["ticks_advanced"], 10);
    let state = command(&[
        "sim",
        "inspect",
        file,
        "--ticks",
        "10",
        "--trigger-reset-pulse",
        r#"{"label":"Boot"}"#,
    ]);
    assert_eq!(state["reset_pulse_remaining"]["1"], 2);
    assert_eq!(state["active_breakpoints"], json!([]));
    std::fs::remove_file(path).unwrap();
}
