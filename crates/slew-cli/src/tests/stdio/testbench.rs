use super::{
    BIN, Client,
    memory_project::{memory_project, native},
};
use serde_json::{Value, json};
use slew_core::{Component, Kind, Point};
use std::{fs, process::Command};

#[test]
fn one_shot_and_session_agree_on_isolated_tests() {
    let dir = std::env::temp_dir().join(format!("bench-{:016x}", getrandom::u64().unwrap()));
    fs::create_dir(&dir).unwrap();
    let mut project = slew_file::parse_native(&memory_project()).unwrap();
    let mut pin = Component::new(Kind::Pin, Point::ZERO);
    pin.label = "Start".into();
    project.main_circuit_mut().circuit.add_component(pin);
    fs::write(dir.join("suite.lrs"), native(project)).unwrap();
    fs::write(dir.join("load.hex"), "v2.0 raw\na5 10\n").unwrap();
    let mut suite = json!({"setup":[{"memory_write":{"target":"Left/Data","hex_path":"load.hex"}}],
    "watch":["Start","Left/Output","Left/Clk"],
    "steps":[
        {"set_input":{"target":"Start","value":1}},
        {"assert":{"target":"Start","op":"is_known"}},
        {"run":{"ticks":20,"until":{"target":"Left/Clk","op":"falling"}}},
        {"assert":{"target":"Left/Output","op":"eq","value":"0xa5"}},
        {"assert_memory":{"target":"Left/Data","address":0,"words":[165,16]}},
        {"assert_memory":{"target":"Right/Code","address":2,"words":["0x81"]}}
    ]});
    let root = dir.to_str().unwrap();
    let standalone = |spec: &Value| {
        let mut spec = spec.clone();
        spec["protocol"] = 2.into();
        spec["path"] = "suite.lrs".into();
        fs::write(dir.join("test.json"), spec.to_string()).unwrap();
        let result = Command::new(BIN)
            .args(["--root", root, "sim", "test", "test.json"])
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(result.status.success(), report["data"]["passed"] == true);
        report
    };
    let report = standalone(&suite);
    assert_eq!(report["data"]["passed"], true, "{report}");
    assert_eq!(report["data"]["assertions_passed"], 4);
    assert_eq!(report["data"]["ticks"], 2);

    let mut cli = Client::start(&["--root", root, "serve"]);
    let a = cli.data("project_open", json!({"path":"suite.lrs"}))["session_id"].clone();
    for action in ["netlist", "check"] {
        let output = Command::new(BIN)
            .args([
                "--root",
                root,
                "inspect",
                action,
                "suite.lrs",
                "--circuit",
                "Bank",
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        let result = cli.tool(
            &format!("project_{action}"),
            json!({"session":a,"circuit":"Bank"}),
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            result
        );
    }
    let opened = cli.tool("simulation_open", json!({"session":a,"circuit":"Bank"}));
    assert_eq!(opened["data"]["root"]["name"], "Bank");
    let call = |client: &mut Client, spec: &Value| {
        let mut args = spec.clone();
        args["session"] = a.clone();
        client.tool("simulation_test", args)
    };
    assert_eq!(call(&mut cli, &suite), report);
    suite["steps"][3]["assert"]["value"] = 12.into();
    suite["steps"][3]["assert"]["message"] = "Incorrect byte".into();
    let failed = standalone(&suite);
    assert_eq!(call(&mut cli, &suite), failed);
    let failure = &failed["data"]["failure"];
    assert_eq!(failed["ok"], true);
    assert_eq!(failed["data"]["passed"], false);
    assert_eq!(failed["data"]["assertions_total"], 4);
    assert_eq!(failed["data"]["assertions_passed"], 1);
    assert_eq!(failure["step_index"], 3);
    assert_eq!(failure["tick"], 2);
    assert_eq!(failure["expected"], 12);
    assert_eq!(failure["message"], "Incorrect byte");
    assert_eq!(
        failure["actual"],
        json!({"bits":8,"binary":"10100101","number":165})
    );
    let last = &failure["recent_trace"][3];
    assert_eq!(last["tick"], 2);
    assert_eq!(last["step_index"], 2);
    assert_eq!(last["settled"], true);
    assert_eq!(last["values"], json!(["1", "10100101", "0"]));
    assert_eq!(failure["differing_mask"], 165 ^ 12);
    assert_eq!(failure["differing_bits"], json!([0, 3, 5, 7]));
    assert_eq!(failure["resolved_target"]["component"]["label"], "Output");
    suite["vcd"] = json!({"output":"failed.vcd"});
    suite["session"] = a.clone();
    cli.send(json!({"tool":"simulation_test","arguments":suite}));
    let result = cli.read();
    assert_eq!(result["data"]["vcd"]["samples"], 4, "{result}");
    assert!(dir.join("failed.vcd").is_file());
    cli.send(json!({"tool":"simulation_state","arguments":{"session":a}}));
    let current = cli.read();
    assert_eq!(current["data"]["ticks"], 0);
    assert_eq!(current["data"]["root"], opened["data"]["root"]);
    assert_eq!(current["data"]["probes"], opened["data"]["probes"]);
    assert_eq!(
        call(
            &mut cli,
            &json!({"setup":[{"memory_write":{"target":"Left/Data","hex_path":"../load.hex"}}],"steps":[{"reset":{}}]})
        )["error"]["code"],
        "path_outside_root"
    );
    cli.finish();
    fs::remove_dir_all(dir).unwrap();
}
