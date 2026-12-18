use super::BIN;
use serde_json::Value;
use std::{fs, path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("agent-sdk-{:016x}", getrandom::u64().unwrap()));
        fs::create_dir(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
    fn run(&self, args: &[&str]) -> Value {
        let output = Command::new(BIN)
            .arg("--root")
            .arg(&self.0)
            .args(args)
            .output()
            .unwrap();
        let data: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| panic!("{args:?}: {output:?}"));
        assert_eq!(data["ok"], output.status.success(), "{args:?} {data}");
        data
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn raw(args: &[&str]) -> String {
    let result = Command::new(BIN).args(args).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn schema_exports_match_help_mcp_and_guide() {
    let tools = logisim_agent::mcp::tool_list()["tools"].clone();
    let fixture = Fixture::new();
    let schema = fixture.run(&["schema"])["data"].clone();
    let help = fixture.run(&["--help"])["data"].clone();
    assert_eq!(schema["commands"], help["commands"]);
    for command in ["cli", "mcp", "test", "lrs", "schema", "sdk", "script"] {
        assert!(schema["commands"][command].is_string(), "{command}");
    }
    assert_eq!(schema["tools"], tools);
    assert_eq!(help["tools"], tools);
    assert_eq!(schema["tool_count"], tools.as_array().unwrap().len());
    assert_eq!(schema["protocol"], logisim_agent::PROTOCOL);
    assert_eq!(schema["schema_version"], 1);
    let guide = include_str!("../../../../../docs/agent.md");
    let policy = &schema["policies"]["AuthoringPolicy"]["properties"];
    for (section, object) in policy.as_object().unwrap() {
        for (name, field) in object["properties"].as_object().unwrap() {
            let flag = if name == "preset" {
                "--routing-preset".to_owned()
            } else {
                format!("--{}", name.replace('_', "-"))
            };
            let prefix = format!("| `{flag}` | `{section}.{name}` |");
            let row = guide
                .lines()
                .find(|line| line.starts_with(&prefix))
                .unwrap_or_else(|| panic!("Missing {flag} in Agent guide"));
            assert!(
                schema["commands"]["script"]
                    .as_str()
                    .unwrap()
                    .contains(&flag)
            );
            if let Some(choices) = field["enum"].as_array() {
                for choice in choices {
                    assert!(row.contains(choice.as_str().unwrap()), "{row}");
                }
            } else if field.get("minimum").is_some() {
                assert!(
                    row.contains(&format!("{}–{}", field["minimum"], field["maximum"])),
                    "{row}"
                );
            }
            let default = field["default"].to_string();
            assert_eq!(
                row.split('|').nth(4).unwrap().trim().trim_matches('`'),
                default.trim_matches('"')
            );
        }
    }
    for code in [
        "invalid_arguments",
        "route_blocked",
        "width_mismatch",
        "script_timeout",
        "python_unavailable",
    ] {
        assert!(schema["error_codes"][code].is_string());
    }
    for format in ["json", "markdown", "python-stubs"] {
        let args = ["schema", "--format", format];
        let text = raw(&args);
        assert_eq!(text, raw(&args));
        let filtered = raw(&["schema", "--format", format, "--tool", "project_check"]);
        if format == "json" {
            assert_eq!(
                serde_json::from_str::<Value>(&text).unwrap()["data"],
                schema
            );
            assert_eq!(
                serde_json::from_str::<Value>(&filtered).unwrap()["data"]["tool_count"],
                1
            );
        }
        if format == "markdown" {
            assert!(text.contains("##### `layout_circuit`"));
            assert!(text.contains("place_single_fanout_constants"));
        }
        if format == "python-stubs" {
            assert!(text.contains("ops: Sequence[Data]"));
        }
        for tool in tools.as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            assert!(guide.contains(name), "{name}");
            let needle = match format {
                "json" => format!(r#""name":"{name}""#),
                "markdown" => format!("#### `{name}`"),
                _ => format!("Literal[\"{name}\"]"),
            };
            assert!(text.contains(&needle), "{format} {name}");
            assert_eq!(
                filtered.contains(&needle),
                name == "project_check",
                "{format} {name}"
            );
        }
    }
    assert_eq!(
        fixture.run(&["schema", "--tool", "bogus"])["error"]["code"],
        "unknown_tool"
    );
    assert_eq!(
        fixture.run(&["schema", "--output", "../api"])["error"]["code"],
        "path_outside_root"
    );
}

#[test]
fn bundled_sdk_and_stubs_match_and_run_standalone() {
    let fixture = Fixture::new();
    let sdk = ["sdk", "python", "--output", "logisim_agent.py"];
    let exported = fixture.run(&sdk);
    assert_eq!(exported["ok"], true, "{exported}");
    assert_eq!(
        fs::read_to_string(fixture.0.join("logisim_agent.py")).unwrap(),
        raw(&["sdk", "python"])
    );
    assert_eq!(fixture.run(&sdk)["error"]["code"], "conflict");
    assert_eq!(
        fixture.run(&[
            "schema",
            "--format",
            "python-stubs",
            "--output",
            "logisim_agent.pyi"
        ])["ok"],
        true
    );
    assert_eq!(fixture.run(&["schema", "--output", "api.json"])["ok"], true);
    let result = Command::new(if cfg!(windows) { "python" } else { "python3" })
        .current_dir(&fixture.0)
        .arg("-c")
        .arg(
            r#"
import ast, hashlib, json, sys, typing
from pathlib import Path
import logisim_agent as sdk

source = Path("logisim_agent.py").read_bytes()
assert hashlib.sha256(source).hexdigest() == sys.argv[2]
schema = json.loads(Path("api.json").read_bytes())
assert sdk.AuthoringPolicy().to_dict() == schema["policies"]["AuthoringPolicy"]["default"]
for cls in [sdk.RoutingPolicy, sdk.SubcircuitPolicy, sdk.AuthoringPolicy]:
    props = schema["policies"][cls.__name__]["properties"]
    hints = typing.get_type_hints(cls)
    assert set(hints) == set(props)
    for name, spec in props.items():
        if "enum" in spec:
            assert list(typing.get_args(hints[name])) == spec["enum"]

def signatures(src):
    result = {}
    def visit(nodes, prefix):
        for node in nodes:
            if isinstance(node, ast.ClassDef):
                visit(node.body, node.name + ".")
            if isinstance(node, ast.FunctionDef) and (
                not node.name.startswith("_") or node.name.startswith("__")
            ):
                result[prefix + node.name] = ast.dump(node.args), ast.dump(node.returns)
    visit(ast.parse(src).body, "")
    return result
stubs = signatures(Path("logisim_agent.pyi").read_bytes())
assert signatures(source) == stubs
assert {"Project.metrics", "PatchBuilder.layout_circuit", "PatchBuilder.route_nets", "PatchBuilder.auto_partition"} <= stubs.keys()
assert schema["tool_count"] == 34
patch = next(tool for tool in schema["tools"] if tool["name"] == "project_patch")
ops = {v["properties"]["op"]["const"]: v["properties"]
       for v in patch["inputSchema"]["properties"]["ops"]["items"]["oneOf"]}
assert len(ops) == 20
assert ops["layout_circuit"]["nets"]["items"] == ops["connect_net"]["endpoints"]
assert ops["auto_partition"]["policy"] == schema["policies"]["AuthoringPolicy"]
assert ops["route_nets"]["policy"] == schema["policies"]["RoutingPolicy"]

with sdk.Agent(sys.argv[1], root=Path.cwd(), memory_limit_mib=256) as agent:
    with agent.create("test.lrs", main="Top", id_seed="test") as project:
        assert project.snapshot()["circuits"][0]["name"] == "Top"
        project.save()
        project.convert("copy.lrs")
    with agent.open("copy.lrs") as project:
        assert project.check()["ok"]
    try:
        agent.open("../outside.lrs")
    except sdk.AgentError as error:
        assert error.code == "path_outside_root"
    else:
        raise AssertionError("root ignored")
"#,
        )
        .arg(BIN)
        .arg(exported["data"]["sha256"].as_str().unwrap())
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
}

#[test]
fn supervised_script_routes_saves_simulates_and_rejects_bad_auth() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("managed.py"),
        r#"
import json, os, socket, sys
from pathlib import Path
import logisim_agent as sdk

with sdk.managed() as ctx:
    assert ctx.root == Path(__file__).parent
    assert ctx.output == ctx.root / "board.lrs"
    assert ctx.policy.routing.max_crossings == 0
    assert ctx.policy.routing.tunnel_policy == "auto"
    assert ctx.policy.subcircuits.auto_subcircuits
    assert ctx.policy.to_dict() == json.loads(os.environ["LOGISIM_AGENT_POLICY"])
    assert ctx.policy_fields == {"routing.max_crossings", "routing.max_wire_span",
                                 "routing.tunnel_policy", "subcircuits.auto_subcircuits"}
    assert sys.argv[1:] == ["--hello", "two words"]
    host, port = os.environ["LOGISIM_AGENT_ADDR"].split(":")
    with socket.create_connection((host, int(port)), timeout=2) as sock:
        sock.sendall(b'{"auth":"bad"}\n{"tool":"project_catalog","arguments":{}}\n')
        try:
            assert sock.recv(1) == b""
        except ConnectionResetError:
            pass
    with ctx.agent.create(ctx.output, main="Top", id_seed="board") as project:
        patch = (sdk.PatchBuilder(policy=ctx.policy)
                 .add_component("Pin", (0, 0), alias="a", properties={"label":"A"})
                 .add_component("Pin", (200, 0), alias="b",
                                properties={"label":"B","output":True,"facing":"west"})
                 .connect_ports({"alias":"a","port":"io"}, {"alias":"b","port":"io"}))
        assert patch.ops[-1]["fallback"] == "tunnel"
        assert project.patch(patch, dry_run=True)["changes"] == project.patch(patch)["changes"]
        assert project.check()["summary"]["errors"] == 0
        assert project.save()["saved"]
        sim = project.simulation
        sim.open(mode="stable")
        sim.set_input(label="A", value=1)
        assert sim.state(watch=["B"])["watch"][0]["number"] == 1
        checkpoint = sim.checkpoint()["checkpoint_id"]
        with sim.fork(checkpoint) as fork:
            fork.simulation.set_input(label="A", value=0)
            assert fork.simulation.state(watch=["B"])["watch"][0]["number"] == 0
        sim.restore(checkpoint)
        assert sim.state(watch=["B"])["watch"][0]["number"] == 1
    try:
        ctx.agent.open("../outside.lrs")
    except sdk.AgentError as error:
        assert error.code == "path_outside_root"
    else:
        raise AssertionError("root ignored")
print(Path(sdk.__file__).parent)
"#,
    )
    .unwrap();
    let reply = fixture.run(&[
        "--memory-limit-mib",
        "256",
        "script",
        "run",
        "managed.py",
        "--timeout",
        "10",
        "--output",
        "board.lrs",
        "--max-crossings",
        "0",
        "--auto-subcircuits",
        "--policy-json",
        r#"{"routing":{"max_crossings":12,"tunnel_policy":"never","max_wire_span":150}}"#,
        "--tunnel-policy",
        "auto",
        "--",
        "--hello",
        "two words",
    ]);
    assert_eq!(reply["ok"], true, "{reply}");
    let data = &reply["data"];
    assert_eq!(data["exit_code"], 0);
    assert_eq!(data["requests_served"], 17);
    assert_eq!(data["policy"]["routing"]["max_wire_span"], 150);
    assert_eq!(data["stderr"], "");
    let temp = PathBuf::from(data["stdout"].as_str().unwrap().trim());
    assert!(temp.is_absolute() && !temp.exists());
    assert!(
        fs::read(fixture.0.join("board.lrs"))
            .unwrap()
            .starts_with(b"LRS\0")
    );
}

#[test]
fn script_options_validate_before_launch_and_contain_host_paths() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("policy.json"),
        r#"{"routing":{"max_crossings":12}}"#,
    )
    .unwrap();
    fs::write(
        fixture.0.join("run.py"),
        r#"
import logisim_agent
with logisim_agent.connect() as ctx:
    assert ctx.policy.routing.max_crossings == 12
    assert ctx.policy.routing.preset == "low_crossing"
    assert ctx.output is None
"#,
    )
    .unwrap();
    let run = |flags: &[&str]| fixture.run(&[&["script", "run", "run.py"][..], flags].concat());
    assert_eq!(
        run(&[
            "--policy-file",
            "policy.json",
            "--routing-preset",
            "low_crossing"
        ])["ok"],
        true
    );
    for args in [
        &["--timeout", "0"][..],
        &["--timeout", "3601"],
        &["--max-crossings", "501"],
        &["--max-fanout-direct", "1"],
        &["--max-external-ports", "129"],
        &["--auto-subcircuits", "--auto-subcircuits"],
        &["--policy-json", "{}", "--policy-file", "policy.json"],
        &["--policy-json", r#"{"routing":{"extra":12}}"#],
        &["--policy-json", r#"{"routing":{},"routing":{}}"#],
        &["--congestion-passes", "17"],
        &["--routing-preset", "guess"],
        &["--max-components-per-sheet", "4"],
    ] {
        assert_eq!(run(args)["error"]["code"], "invalid_arguments", "{args:?}");
    }
    for args in [
        &["script", "run", "../outside.py"][..],
        &["script", "run", "run.py", "--output", "../outside.lrs"],
        &[
            "script",
            "run",
            "run.py",
            "--policy-file",
            "../outside.json",
        ],
        &["sdk", "python", "--output", "../outside.py"],
    ] {
        assert_eq!(
            fixture.run(args)["error"]["code"],
            "path_outside_root",
            "{args:?}"
        );
    }
    assert_eq!(
        run(&[
            "--python",
            fixture.0.join("missing-python").to_str().unwrap()
        ])["error"]["code"],
        "python_unavailable"
    );
}

#[test]
fn child_failure_captures_bounded_output_and_reports_exit_status() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("run.py"),
        r#"
import sys
print("start" + "x" * 200000)
print("failure" + "y" * 200000, file=sys.stderr)
sys.exit(7)
"#,
    )
    .unwrap();
    let reply = fixture.run(&["script", "run", "run.py", "--timeout", "10"]);
    assert_eq!(reply["error"]["code"], "script_failed", "{reply}");
    let details = &reply["error"]["details"];
    assert_eq!(details["exit_code"], 7);
    for (key, prefix) in [("stdout", "start"), ("stderr", "failure")] {
        let text = details[key].as_str().unwrap();
        assert!(text.starts_with(prefix));
        assert_eq!(text.len(), 65536);
        assert_eq!(details[format!("{key}_truncated")], true);
    }
}

#[test]
fn timeout_reaps_the_interpreter_and_removes_the_private_sdk() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("run.py"),
        r#"
import os, time, logisim_agent
from pathlib import Path
ctx = logisim_agent.connect()
print(os.getpid())
print(Path(logisim_agent.__file__).parent)
time.sleep(30)
"#,
    )
    .unwrap();
    let start = std::time::Instant::now();
    let reply = fixture.run(&["script", "run", "run.py", "--timeout", "1"]);
    assert_eq!(reply["error"]["code"], "script_timeout", "{reply}");
    assert!(start.elapsed().as_secs() < 10);
    let mut output = reply["error"]["details"]["stdout"]
        .as_str()
        .unwrap()
        .lines();
    let _pid: u32 = output.next().unwrap().parse().unwrap();
    #[cfg(target_os = "linux")]
    assert!(!PathBuf::from(format!("/proc/{_pid}")).exists());
    assert!(!PathBuf::from(output.next().unwrap()).exists());
}

#[test]
fn managed_policy_routes_partitions_measures_and_runs_stable() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("batch.py"),
        r#"
import logisim_agent as sdk

with sdk.managed() as ctx, ctx.agent.create("batch.lrs") as project:
    patch = (sdk.PatchBuilder(policy=ctx.policy)
        .add_component("Pin", (0,0), alias="a", properties={"label":"A"})
        .add_component("NOT Gate", (200,0), alias="first")
        .add_component("NOT Gate", (400,0), alias="last")
        .add_component("Pin", (2500,0), alias="b",
                       properties={"label":"B","output":True,"facing":"west"})
        .layout_circuit(1, [
            [{"alias":"a","port":0},{"alias":"first","port":"in0"}],
            [{"alias":"first","port":0},{"alias":"last","port":"in0"}],
            [{"alias":"last","port":0},{"label":"B","port":0}],
        ], pinned=[{"alias":"b"}], origin=(80,80), column_gap=150)
        .route_nets(1, [
            {"endpoints":[{"alias":"a","port":0},{"alias":"first","port":"in0"}]},
            {"endpoints":[{"alias":"first","port":0},{"alias":"last","port":"in0"}]},
            {"endpoints":[{"alias":"last","port":0},{"alias":"b","port":0}], "name":"done"},
        ])
        .auto_partition(1))
    changes = project.patch(patch)["changes"]
    assert changes[-3]["moved_components"] == 3
    assert changes[-2]["summary"]["routed_tunnel"] == 1
    assert changes[-1]["extracted"][0]["name"] == "Block_1"
    assert project.metrics()["totals"]["circuits"] == 2
    assert project.metrics(1)["totals"]["tunnels"] >= 2
    assert project.check()["summary"]["errors"] == 0
    sim = project.simulation
    sim.open(mode="stable")
    for value in [0, 1]:
        sim.set_input(label="A", value=value)
        assert sim.state(watch=["B"])["watch"][0]["number"] == value
"#,
    )
    .unwrap();
    let reply = fixture.run(&[
        "script",
        "run",
        "batch.py",
        "--tunnel-policy",
        "auto",
        "--auto-subcircuits",
    ]);
    assert_eq!(reply["ok"], true, "{reply}");
}
