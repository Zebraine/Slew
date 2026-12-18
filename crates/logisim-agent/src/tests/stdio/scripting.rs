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
    assert_eq!(schema["tools"], tools);
    assert_eq!(help["tools"], tools);
    assert_eq!(schema["tool_count"], tools.as_array().unwrap().len());
    assert_eq!(schema["protocol"], logisim_agent::PROTOCOL);
    assert_eq!(schema["schema_version"], 1);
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
        for tool in tools.as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            assert!(
                include_str!("../../../../../docs/agent.md").contains(name),
                "{name}"
            );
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
assert signatures(source) == signatures(Path("logisim_agent.pyi").read_bytes())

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
