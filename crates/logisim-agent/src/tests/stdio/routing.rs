use super::Client;
use serde_json::{Value, json};
use std::fs;

fn full_adder() -> Vec<Value> {
    let mut ops = Vec::new();
    for (label, x, y, output) in [
        ("A", 0, 0, false),
        ("B", 0, 80, false),
        ("Cin", 0, 200, false),
        ("Sum", 520, 40, true),
        ("Cout", 620, 180, true),
    ] {
        ops.push(json!({"op":"add_component","circuit":1,"kind":"Pin","alias":label,"position":[x,y],
            "properties":{"label":label,"output":output,"facing":if output {"west"} else {"east"}}}));
    }
    for (alias, kind, x, y) in [
        ("p", "XOR Gate", 160, 20),
        ("g", "AND Gate", 160, 120),
        ("sum", "XOR Gate", 340, 40),
        ("h", "AND Gate", 340, 160),
        ("carry", "OR Gate", 500, 180),
    ] {
        ops.push(json!({"op":"add_component","circuit":1,"kind":kind,"alias":alias,"position":[x,y],"properties":{"inputs":2}}));
    }
    for (a, port, b, c, input) in [
        ("A", "io", "p", "g", "in0"),
        ("B", "io", "p", "g", "in1"),
        ("p", "out", "sum", "h", "in0"),
        ("Cin", "IO", "sum", "h", "in1"),
    ] {
        ops.push(json!({"op":"connect_net","circuit":1,"endpoints":[
            {"alias":a,"port":port},{"alias":b,"port":input},{"alias":c,"port":input}]}));
    }
    for (a, b, port) in [
        ("g", "carry", "in0"),
        ("h", "carry", "in1"),
        ("sum", "Sum", "io"),
        ("carry", "Cout", "io"),
    ] {
        ops.push(json!({"op":"connect_ports","circuit":1,"from":{"alias":a,"port":0},"to":{"alias":b,"port":port}}));
    }
    ops
}

#[test]
fn seeded_full_adder_routes_and_simulates_identically_over_cli_and_mcp() {
    let dir = std::env::temp_dir().join(format!("adder-{:016x}", getrandom::u64().unwrap()));
    fs::create_dir(&dir).unwrap();
    let build = |transport: &str| {
        let mut client = Client::start(&["--root", dir.to_str().unwrap(), transport]);
        if transport == "mcp" {
            client.initialize("2025-11-25");
        }
        let mut call = |tool: &str, args: Value| {
            let reply = if transport == "mcp" {
                client.tool(tool, args)["result"]["structuredContent"].clone()
            } else {
                client.send(json!({"tool":tool,"arguments":args}));
                client.read()
            };
            assert_eq!(reply["ok"], true, "{tool} {reply}");
            reply["data"].clone()
        };
        let path = format!("{transport}.lrs");
        let created = call(
            "project_create",
            json!({"path":path,"id_seed":"full-adder"}),
        );
        let id = &created["session_id"];
        let snapshot = json!({"session":id});
        let before = call("project_snapshot", snapshot.clone());
        let patch = |dry| json!({"session":id,"ops":full_adder(),"dry_run":dry});
        let preview = call("project_patch", patch(true));
        assert_eq!(before, call("project_snapshot", snapshot.clone()));
        let applied = call("project_patch", patch(false));
        assert_eq!(preview["changes"], applied["changes"]);
        let after = call("project_snapshot", snapshot.clone());
        let wires = after["circuits"][0]["wires"].as_array().unwrap();
        let mut reported = Vec::new();
        for change in &applied["changes"].as_array().unwrap()[10..] {
            assert_eq!(change["mode"], "wire");
            assert_eq!(change["tunnels"], json!([]));
            let segments = change["wires"].as_array().unwrap();
            assert!(!segments.is_empty());
            reported.extend(segments.iter().cloned());
        }
        reported.sort_by_key(|w| w["id"].as_u64());
        assert_eq!(&reported, wires);
        let check = call("project_check", snapshot.clone());
        assert_eq!(
            check["summary"],
            json!({"errors":0,"warnings":0}),
            "{check}"
        );
        let mut steps = Vec::new();
        for input in 0..8u32 {
            for (bit, label) in ["A", "B", "Cin"].iter().enumerate() {
                steps.push(json!({"set_input":{"target":label,"value":(input>>bit)&1}}));
            }
            for (bit, label) in ["Sum", "Cout"].iter().enumerate() {
                steps.push(json!({"assert":{"target":label,"op":"eq","value":(input.count_ones()>>bit)&1}}));
            }
        }
        let result = call("simulation_test", json!({"session":id,"steps":steps}));
        assert_eq!(result["passed"], true, "{result}");
        assert_eq!(result["assertions_passed"], 16);
        let table = call("simulation_truth_table", snapshot.clone());
        assert_eq!(table["evaluated_vectors"], 8);
        for (i, row) in table["rows"].as_array().unwrap().iter().enumerate() {
            assert_eq!(row["inputs"], json!({"A":i&1,"B":i>>1&1,"Cin":i>>2}));
            assert_eq!(row["outputs"]["Sum"]["number"], i.count_ones() & 1);
            assert_eq!(row["outputs"]["Cout"]["number"], i.count_ones() >> 1);
        }
        call("project_save", snapshot.clone());
        let flat = fs::read(dir.join(&path)).unwrap();
        let extract = |dry| {
            json!({"session":id,"dry_run":dry,"ops":[
                {"op":"extract_subcircuit","circuit":1,"name":"HalfAdder","alias":"ha","instance_alias":"stage",
                    "components":[{"id":applied["changes"][5]["id"]},{"agent_id":applied["changes"][6]["agent_id"]}]},
                {"op":"set_appearance","circuit_alias":"ha","width":100,"height":100,"title":"HA",
                    "ports":[{"pin":{"label":"A"},"side":"west","offset":20},{"pin":{"label":"B"},"position":[0,80]},
                             {"pin":{"label":"out_0"},"side":"east","offset":20},{"pin":{"label":"out_1"},"position":[100,80]}]},
                {"op":"update_component","alias":"stage","properties":{"label":"first"}}
            ]})
        };
        let saved = call("project_snapshot", snapshot.clone());
        let preview = call("project_patch", extract(true));
        assert_eq!(saved, call("project_snapshot", snapshot.clone()));
        let extracted = call("project_patch", extract(false));
        assert_eq!(preview["changes"], extracted["changes"]);
        let change = &extracted["changes"][0];
        let circuits = call("project_snapshot", snapshot.clone())["circuits"].clone();
        assert_eq!(circuits[1]["custom_appearance"], true);
        assert_eq!(circuits[1]["agent_id"], change["new_circuit_agent_id"]);
        assert_eq!(circuits[1]["id"], change["new_circuit_id"]);
        assert_eq!(change["boundary_pins"].as_array().unwrap().len(), 4);
        assert_eq!(change["tunnels"], json!([]));
        let instance = circuits[0]["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == change["instance_id"])
            .unwrap();
        assert_eq!(instance["agent_id"], change["instance_agent_id"]);
        assert_eq!(instance["label"], "first");
        for def in circuits.as_array().unwrap() {
            let wires = change["wires"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|w| w["circuit"] == def["id"])
                .collect::<Vec<_>>();
            assert!(!wires.is_empty());
            for wire in wires {
                assert!(
                    def["wires"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|w| w["agent_id"] == wire["agent_id"]
                            && w["from"] == wire["from"]
                            && w["to"] == wire["to"])
                );
            }
        }
        let check = call("project_check", snapshot.clone());
        assert_eq!(
            check["summary"],
            json!({"errors":0,"warnings":0}),
            "{check}"
        );
        let result = call("simulation_test", json!({"session":id,"steps":steps}));
        assert_eq!(result["passed"], true, "{result}");
        assert_eq!(result["assertions_passed"], 16);
        let proof = call(
            "circuit_equivalence",
            json!({"session":id,"other_path":path}),
        );
        assert_eq!(proof["equivalent"], true, "{proof}");
        assert_eq!(proof["proof"], "exhaustive");
        assert_eq!(proof["evaluated_vectors"], 16);
        let half = call(
            "simulation_truth_table",
            json!({"session":id,"circuit":change["new_circuit_agent_id"]}),
        );
        assert_eq!(half["evaluated_vectors"], 4);
        assert_eq!(half["circuit"]["name"], "HalfAdder");
        call("project_save", snapshot);
        let reopened = call("project_open", json!({"path":path}));
        let result = call(
            "simulation_test",
            json!({"session":reopened["session_id"],"steps":steps}),
        );
        assert_eq!(result["assertions_passed"], 16, "{result}");
        client.finish();
        (
            applied["changes"].clone(),
            extracted["changes"].clone(),
            flat,
            fs::read(dir.join(path)).unwrap(),
        )
    };
    assert_eq!(build("cli"), build("mcp"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn project_metrics_match_over_cli_and_mcp_on_both_pipeline_projects() {
    let mut cli = Client::start(&["cli"]);
    let mut mcp = Client::start(&["mcp"]);
    mcp.initialize("2025-11-25");
    for (relative, components, nets, tunnels, crossings) in [
        (
            "agent/pipeline-interrupt/pipeline-interrupt.lrs",
            95,
            72,
            0,
            5,
        ),
        ("course/pipeline-interrupt.lrs", 649, 601, 1283, 28),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(relative)
            .canonicalize()
            .unwrap();
        cli.send(json!(["project", "open", "--path", path]));
        let id = cli.read()["data"]["session_id"].clone();
        let peer=mcp.tool("project_open",json!({"path":path}))["result"]["structuredContent"]["data"]["session_id"].clone();
        cli.send(json!(["project", "metrics", "--session", id]));
        let report = cli.read()["data"].clone();
        assert_eq!(
            report,
            mcp.tool("project_metrics", json!({"session":peer}))["result"]["structuredContent"]["data"]
        );
        let main = report["circuits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["is_main"] == true)
            .unwrap();
        assert_eq!(main["non_tunnel_components"], components);
        assert_eq!(main["multi_endpoint_nets"], nets);
        assert_eq!(main["top_longest_nets"].as_array().unwrap().len(), 10);
        assert_eq!(main["tunnels"], tunnels);
        assert_eq!(main["wire_crossings"], crossings);
        cli.send(json!([
            "project",
            "metrics",
            "--session",
            id,
            "--circuit",
            main["name"]
        ]));
        let selected = cli.read()["data"].clone();
        assert_eq!(selected["circuits"], json!([main]));
        assert_eq!(selected["totals"]["circuits"], 1);
        assert_eq!(
            selected["totals"]["total_wire_length"],
            main["total_wire_length"]
        );
        assert_eq!(
            selected,
            mcp.tool(
                "project_metrics",
                json!({"session":peer,"circuit":main["agent_id"]})
            )["result"]["structuredContent"]["data"]
        );
    }
    cli.finish();
    mcp.finish();
}
