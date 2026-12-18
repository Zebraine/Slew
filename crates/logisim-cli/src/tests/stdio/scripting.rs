use super::BIN;
use serde_json::Value;
use std::{fs, path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("cli-sdk-{:016x}", getrandom::u64().unwrap()));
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
fn bundled_sdk_and_stubs_match_and_run_standalone() {
    let fixture = Fixture::new();
    let sdk = ["python", "sdk", "--output", "logisim_cli.py"];
    let exported = fixture.run(&sdk);
    assert_eq!(exported["ok"], true, "{exported}");
    assert_eq!(
        fs::read_to_string(fixture.0.join("logisim_cli.py")).unwrap(),
        raw(&["python", "sdk"])
    );
    assert_eq!(fixture.run(&sdk)["error"]["code"], "conflict");
    assert_eq!(
        fixture.run(&["python", "stubs", "--output", "logisim_cli.pyi"])["ok"],
        true
    );
    assert_eq!(
        fs::read_to_string(fixture.0.join("logisim_cli.pyi")).unwrap(),
        raw(&["python", "stubs"])
    );
    let result = Command::new(if cfg!(windows) { "python" } else { "python3" })
        .current_dir(&fixture.0)
        .arg("-c")
        .arg(
            r#"
import ast, hashlib, sys
from pathlib import Path
import logisim_cli as sdk

source = Path("logisim_cli.py").read_bytes()
assert hashlib.sha256(source).hexdigest() == sys.argv[2]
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
stubs = signatures(Path("logisim_cli.pyi").read_bytes())
assert signatures(source) == stubs
assert {"Project.metrics", "PatchBuilder.layout_circuit", "PatchBuilder.route_nets", "PatchBuilder.auto_partition"} <= stubs.keys()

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
import logisim_cli as sdk

with sdk.managed() as ctx:
    assert ctx.root == Path(__file__).parent
    policy = sdk.AuthoringPolicy(sdk.RoutingPolicy(tunnel_policy="auto"))
    assert sys.argv[1:] == ["--hello", "two words"]
    host, port = os.environ["LOGISIM_CLI_ADDR"].split(":")
    with socket.create_connection((host, int(port)), timeout=2) as sock:
        sock.sendall(b'{"auth":"bad"}\n{"tool":"project_catalog","arguments":{}}\n')
        try:
            assert sock.recv(1) == b""
        except ConnectionResetError:
            pass
    with ctx.agent.create("board.lrs", main="Top", id_seed="board") as project:
        patch = (sdk.PatchBuilder(policy=policy)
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
        "run",
        "managed.py",
        "--timeout",
        "10",
        "--",
        "--hello",
        "two words",
    ]);
    assert_eq!(reply["ok"], true, "{reply}");
    let data = &reply["data"];
    assert_eq!(data["exit_code"], 0);
    assert_eq!(data["requests_served"], 17);
    assert!(data.get("policy").is_none() && data.get("output").is_none());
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
        fixture.0.join("run.py"),
        "raise AssertionError('unexpected launch')",
    )
    .unwrap();
    let run = |flags: &[&str]| fixture.run(&[&["run", "run.py"][..], flags].concat());
    for args in [
        &["--timeout", "0"][..],
        &["--timeout", "3601"],
        &["--output", "board.lrs"],
        &["--tunnel-policy", "auto"],
        &["--routing-preset", "compact"],
        &["--max-wire-span", "100"],
        &["--max-crossings", "1"],
        &["--max-fanout-direct", "2"],
        &["--congestion-passes", "1"],
        &["--auto-subcircuits"],
        &["--max-components-per-sheet", "16"],
        &["--max-external-ports", "2"],
        &["--policy-json", "{}"],
        &["--policy-file", "policy.json"],
    ] {
        assert_eq!(run(args)["error"]["code"], "invalid_arguments", "{args:?}");
    }
    for args in [
        &["run", "../outside.py"][..],
        &["python", "sdk", "--output", "../outside.py"],
        &["python", "stubs", "--output", "../outside.pyi"],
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
    let reply = fixture.run(&["run", "run.py", "--timeout", "10"]);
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
import os, time, logisim_cli
from pathlib import Path
ctx = logisim_cli.connect()
print(os.getpid())
print(Path(logisim_cli.__file__).parent)
time.sleep(30)
"#,
    )
    .unwrap();
    let start = std::time::Instant::now();
    let reply = fixture.run(&["run", "run.py", "--timeout", "1"]);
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
import logisim_cli as sdk

with sdk.managed() as ctx, ctx.agent.create("batch.lrs") as project:
    policy = sdk.AuthoringPolicy(sdk.RoutingPolicy(tunnel_policy="auto"),
                                 sdk.SubcircuitPolicy(auto_subcircuits=True))
    patch = (sdk.PatchBuilder(policy=policy)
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
    let reply = fixture.run(&["run", "batch.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}
